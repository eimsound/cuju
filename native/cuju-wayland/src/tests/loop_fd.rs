//! Waker eventfd and timerfd tests.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cuju_platform::PlatformWaker;

use crate::*;

#[test]
fn eventfd_waker_cross_thread_post_and_wake() {
    let waker = WaylandWaker::new().expect("eventfd waker must initialize");
    let waker_background = waker.clone();
    let ran = Arc::new(AtomicBool::new(false));
    let ran_background = Arc::clone(&ran);

    let handle = thread::spawn(move || {
        thread::sleep(Duration::from_millis(15));
        waker_background
            .post(Box::new(move || {
                ran_background.store(true, Ordering::SeqCst);
            }))
            .expect("post from background thread must succeed");
    });

    let mut poll_fd = libc::pollfd {
        fd: waker.fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let poll_result = unsafe { libc::poll(&mut poll_fd, 1, 1000) };
    assert_eq!(poll_result, 1, "poll must wake on eventfd");
    assert_ne!(poll_fd.revents & libc::POLLIN, 0);

    let tasks = waker.drain_tasks();
    assert_eq!(tasks.len(), 1);
    for task in tasks {
        task();
    }
    assert!(ran.load(Ordering::SeqCst));
    handle.join().expect("background thread must join");
}

#[test]
fn timerfd_request_frame_after_accuracy_and_idle_zero_wakeup() {
    let mut timer = TimerFd::new().expect("timerfd must initialize");

    // Disarmed timer must not wake poll.
    let mut idle_poll_fd = libc::pollfd {
        fd: timer.fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let idle_result = unsafe { libc::poll(&mut idle_poll_fd, 1, 10) };
    assert_eq!(idle_result, 0, "disarmed timerfd must not trigger wakeups");

    // 25ms oneshot timer must fire cleanly within reasonable bounds without busy-spinning.
    let start = Instant::now();
    timer
        .arm_once(Duration::from_millis(25))
        .expect("arm_once must succeed");
    let mut poll_fd = libc::pollfd {
        fd: timer.fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let poll_result = unsafe { libc::poll(&mut poll_fd, 1, 500) };
    let elapsed = start.elapsed();
    assert_eq!(poll_result, 1, "timerfd must become readable");
    assert_eq!(timer.read_expirations(true), 1);
    assert!(!timer.is_armed());
    assert!(
        elapsed >= Duration::from_millis(20) && elapsed <= Duration::from_millis(250),
        "25ms timer fired outside expected bounds: {elapsed:?}"
    );
}
