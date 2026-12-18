//! Clipboard pipe transfer tests.

use crate::*;

#[test]
fn clipboard_pipe_write_to_closed_reader_suppresses_sigpipe() {
    let mut pipe_fds = [-1 as libc::c_int; 2];
    assert_eq!(
        unsafe { libc::pipe2(pipe_fds.as_mut_ptr(), libc::O_CLOEXEC) },
        0,
        "pipe2 must succeed"
    );
    // Close the read end so writing triggers EPIPE / SIGPIPE.
    assert_eq!(unsafe { libc::close(pipe_fds[0]) }, 0);

    let mut writer = clipboard::PendingPipeWrite::new(pipe_fds[1], vec![b'z'; 4096]);
    assert!(
        writer.pump(libc::POLLOUT),
        "pump on broken pipe must complete cleanly without panicking or raising SIGPIPE"
    );
    assert_eq!(
        writer.fd(),
        -1,
        "write fd must be cleanly closed on EPIPE"
    );

    let mut pending = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    let has_pending_sigpipe = unsafe {
        libc::sigemptyset(pending.as_mut_ptr());
        libc::sigpending(pending.as_mut_ptr());
        libc::sigismember(pending.as_ptr(), libc::SIGPIPE) == 1
    };
    assert!(
        !has_pending_sigpipe,
        "SIGPIPE must not remain pending on the calling thread"
    );
}

#[test]
fn clipboard_read_pipe_isolates_nonblock_to_read_end() {
    let (read_fd, write_fd) =
        clipboard::create_clipboard_read_pipe().expect("create_clipboard_read_pipe must succeed");
    let read_file_flags = unsafe { libc::fcntl(read_fd, libc::F_GETFL) };
    let write_file_flags = unsafe { libc::fcntl(write_fd, libc::F_GETFL) };
    let read_fd_flags = unsafe { libc::fcntl(read_fd, libc::F_GETFD) };
    let write_fd_flags = unsafe { libc::fcntl(write_fd, libc::F_GETFD) };

    unsafe {
        libc::close(read_fd);
        libc::close(write_fd);
    }

    assert!(read_file_flags >= 0 && write_file_flags >= 0);
    assert_ne!(
        read_file_flags & libc::O_NONBLOCK,
        0,
        "read_fd must be non-blocking"
    );
    assert_eq!(
        write_file_flags & libc::O_NONBLOCK,
        0,
        "write_fd must remain blocking for external >64 KiB clipboard owners"
    );
    assert_ne!(read_fd_flags & libc::FD_CLOEXEC, 0);
    assert_ne!(write_fd_flags & libc::FD_CLOEXEC, 0);
}
