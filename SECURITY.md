# Security Policy

## Status

Cuju is a prerelease **source preview**. There are no stable releases, release branches or backports, and no security guarantees. Fixes, if any, go into the current development line. Windows, macOS, Android and iOS support is experimental and less tested than Linux and Web.

## Scope

In scope: code in this repository. That covers the Clever UI core (`src/`), the Rust workspace and `cuju` CLI (`native/`), the host bridge (`native/cuju-host-bridge/`), the Web runtime (`web/`) and `cuju-i18n/`.

Report problems in third-party code to its own project. That includes the Clever toolchain, Rust crates, system libraries and the optional sibling repositories. If the problem comes from how Cuju uses that code, report it here as well.

## Reporting a vulnerability

Do not use a public issue, pull request, discussion or commit for a security problem. That includes asking for a private channel, even without details.

The planned channel is GitHub private vulnerability reporting on the official Cuju repository. The canonical repository URL has not been published yet, and this file does not say that the channel is enabled. It names no other security contact. Copies and forks elsewhere are not that repository.

1. **If the official Cuju GitHub repository offers private vulnerability reporting**, use it. Open the repository's **Security** tab, choose **Advisories**, then **Report a vulnerability**, and put the details in that private form.
2. **If that is not available** (no official repository yet, or no **Report a vulnerability** button), use only an official private contact, if the Cuju maintainers have published one. Write only that you have a security report for Cuju. Leave out the component, the kind of bug, the impact and any reproduction. Send details only after the maintainers confirm a private channel for them.
3. **If there is no official private contact either**, hold the report until private vulnerability reporting or an official private contact is available. Do not look for another way to reach the maintainers in public.

## Useful details for the private report

- the commit you tested (`git rev-parse HEAD`);
- the platform and target (Linux Wayland/Vulkan, Web, another OS), and the output of `clever --version`, `rustc --version` and, for Web, `node --version`;
- the affected component or file;
- the smallest reproduction you have: steps, a minimal app or `.clvr` file, or input data;
- the attacker's position: for example a malicious app, input event stream, file, image, font, web page or network peer, or local access;
- the impact you saw or expect (crash, memory corruption, data exposure, code execution);
- logs or crash output, with secrets and personal data removed;
- whether the issue is already public, and any fix you suggest.

## What to expect

No response time, fix timeline or disclosure schedule is promised. Please give the maintainers a chance to look into the report before you disclose it publicly, and coordinate the timing with them.
