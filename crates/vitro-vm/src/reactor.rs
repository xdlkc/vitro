use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Interest {
    Read,
    Write,
}

type WaiterCb = Box<dyn FnOnce(Result<(), String>) + Send>;
type JobFn = Box<dyn FnOnce() + Send>;
type WorkerQueue = Arc<(Mutex<(VecDeque<JobFn>, bool)>, Condvar)>;
type WaiterMap = Arc<Mutex<HashMap<(i32, Interest), Vec<WaiterCb>>>>;

pub struct WorkerPool {
    queue: WorkerQueue,
    worker_count: usize,
}

impl WorkerPool {
    pub fn new(worker_count: usize) -> Self {
        let count = worker_count.max(1);
        let queue = Arc::new((Mutex::new((VecDeque::<Box<dyn FnOnce() + Send>>::new(), false)), Condvar::new()));
        for idx in 0..count {
            let q = Arc::clone(&queue);
            let _ = std::thread::Builder::new()
                .name(format!("vitro-worker-{idx}"))
                .spawn(move || {
                    loop {
                        let job = {
                            let (lock, cvar) = &*q;
                            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                            loop {
                                if let Some(task) = guard.0.pop_front() {
                                    break Some(task);
                                }
                                if guard.1 {
                                    break None;
                                }
                                guard = cvar.wait(guard).unwrap_or_else(|p| p.into_inner());
                            }
                        };
                        match job {
                            Some(task) => {
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task));
                            }
                            None => break,
                        }
                    }
                });
        }
        Self {
            queue,
            worker_count: count,
        }
    }

    pub fn worker_count(&self) -> usize {
        self.worker_count
    }

    pub fn spawn<F>(&self, job: F)
    where
        F: FnOnce() + Send + 'static,
    {
        let (lock, cvar) = &*self.queue;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        guard.0.push_back(Box::new(job));
        cvar.notify_one();
    }
}

pub fn default_pool_size() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 16)
}

pub fn global_worker_pool() -> &'static WorkerPool {
    static POOL: OnceLock<WorkerPool> = OnceLock::new();
    POOL.get_or_init(|| WorkerPool::new(default_pool_size()))
}

pub fn reactor_backend_name() -> &'static str {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        "kqueue"
    }
    #[cfg(target_os = "linux")]
    {
        "epoll"
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly",
            target_os = "linux"
        ))
    ))]
    {
        "poll"
    }
    #[cfg(not(unix))]
    {
        "fallback"
    }
}

#[cfg(unix)]
mod unix_io {
    use super::*;
    use std::ffi::{c_int, c_void};

    const F_GETFL: c_int = 3;
    const F_SETFL: c_int = 4;

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    const O_NONBLOCK: c_int = 0x0004;

    #[cfg(target_os = "linux")]
    const O_NONBLOCK: c_int = 0o4000;

    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
        target_os = "linux"
    )))]
    const O_NONBLOCK: c_int = 0x0800;

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    const EINTR_NUM: i32 = 4;
    #[cfg(target_os = "linux")]
    const EINTR_NUM: i32 = 4;
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
        target_os = "linux"
    )))]
    const EINTR_NUM: i32 = 4;

    unsafe extern "C" {
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        fn pipe(fds: *mut c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        fn close(fd: c_int) -> c_int;
    }

    pub fn set_nonblocking(fd: c_int, nonblocking: bool) -> Result<(), String> {
        let flags = unsafe { fcntl(fd, F_GETFL, 0 as c_int) };
        if flags < 0 {
            return Err(format!(
                "fcntl(F_GETFL) failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let new_flags = if nonblocking {
            flags | O_NONBLOCK
        } else {
            flags & !O_NONBLOCK
        };
        if new_flags != flags {
            let rc = unsafe { fcntl(fd, F_SETFL, new_flags) };
            if rc < 0 {
                return Err(format!(
                    "fcntl(F_SETFL) failed: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(())
    }

    fn create_wake_pipe() -> Result<(c_int, c_int), String> {
        let mut fds = [0 as c_int; 2];
        if unsafe { pipe(fds.as_mut_ptr()) } < 0 {
            return Err(format!("pipe() failed: {}", std::io::Error::last_os_error()));
        }
        if let Err(e) = set_nonblocking(fds[0], true).and_then(|()| set_nonblocking(fds[1], true)) {
            unsafe {
                close(fds[0]);
                close(fds[1]);
            }
            return Err(e);
        }
        Ok((fds[0], fds[1]))
    }

    fn drain_pipe(fd: c_int) {
        let mut buf = [0u8; 64];
        loop {
            let n = unsafe { read(fd, buf.as_mut_ptr().cast::<c_void>(), buf.len()) };
            if n <= 0 {
                break;
            }
        }
    }

    fn write_wake_byte(fd: c_int) {
        let byte = [1u8; 1];
        let _ = unsafe { write(fd, byte.as_ptr().cast::<c_void>(), 1) };
    }

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    pub mod backend {
        use super::*;

        const EVFILT_READ: i16 = -1;
        const EVFILT_WRITE: i16 = -2;
        const EV_ADD: u16 = 0x0001;
        const EV_DELETE: u16 = 0x0002;
        const EV_ONESHOT: u16 = 0x0010;

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Kevent {
            ident: usize,
            filter: i16,
            flags: u16,
            fflags: u32,
            data: isize,
            udata: *mut c_void,
        }

        #[repr(C)]
        struct Timespec {
            tv_sec: isize,
            tv_nsec: isize,
        }

        unsafe extern "C" {
            fn kqueue() -> c_int;
            fn kevent(
                kq: c_int,
                changelist: *const Kevent,
                nchanges: c_int,
                eventlist: *mut Kevent,
                nevents: c_int,
                timeout: *const Timespec,
            ) -> c_int;
        }

        pub struct Reactor {
            kq_fd: c_int,
            wake_wr: c_int,
            waiters: WaiterMap,
        }

        impl Default for Reactor {
            fn default() -> Self {
                Self::new()
            }
        }

        impl Reactor {
            pub fn new() -> Self {
                let kq_fd = unsafe { kqueue() };
                assert!(kq_fd >= 0, "kqueue() failed: {}", std::io::Error::last_os_error());
                let (wake_rd, wake_wr) = create_wake_pipe().expect("create wake pipe");

                let reg = Kevent {
                    ident: wake_rd as usize,
                    filter: EVFILT_READ,
                    flags: EV_ADD,
                    fflags: 0,
                    data: 0,
                    udata: std::ptr::null_mut(),
                };
                let rc = unsafe { kevent(kq_fd, &reg, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
                assert!(rc >= 0, "kqueue wake pipe registration failed");

                let waiters: WaiterMap = Arc::new(Mutex::new(HashMap::new()));
                let waiters_bg = Arc::clone(&waiters);

                let _ = std::thread::Builder::new()
                    .name("vitro-kqueue-reactor".to_string())
                    .spawn(move || {
                        let mut events = [Kevent {
                            ident: 0,
                            filter: 0,
                            flags: 0,
                            fflags: 0,
                            data: 0,
                            udata: std::ptr::null_mut(),
                        }; 64];
                        loop {
                            let n = unsafe {
                                kevent(
                                    kq_fd,
                                    std::ptr::null(),
                                    0,
                                    events.as_mut_ptr(),
                                    events.len() as c_int,
                                    std::ptr::null(),
                                )
                            };
                            if n < 0 {
                                let err = std::io::Error::last_os_error();
                                if err.raw_os_error() == Some(EINTR_NUM) {
                                    continue;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(1));
                                continue;
                            }
                            for ev in &events[..n as usize] {
                                if ev.ident == wake_rd as usize {
                                    drain_pipe(wake_rd);
                                    continue;
                                }
                                let fd = ev.ident as i32;
                                let interest = if ev.filter == EVFILT_READ {
                                    Interest::Read
                                } else if ev.filter == EVFILT_WRITE {
                                    Interest::Write
                                } else {
                                    continue;
                                };
                                let cbs = {
                                    let mut guard =
                                        waiters_bg.lock().unwrap_or_else(|p| p.into_inner());
                                    guard.remove(&(fd, interest))
                                };
                                if let Some(list) = cbs {
                                    let pool = global_worker_pool();
                                    for cb in list {
                                        pool.spawn(move || cb(Ok(())));
                                    }
                                }
                            }
                        }
                    });

                Self {
                    kq_fd,
                    wake_wr,
                    waiters,
                }
            }

            pub fn register_oneshot(
                &self,
                fd: i32,
                interest: Interest,
                cb: impl FnOnce(Result<(), String>) + Send + 'static,
            ) {
                {
                    let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
                    guard.entry((fd, interest)).or_default().push(Box::new(cb));
                }
                let filter = match interest {
                    Interest::Read => EVFILT_READ,
                    Interest::Write => EVFILT_WRITE,
                };
                let kev = Kevent {
                    ident: fd as usize,
                    filter,
                    flags: EV_ADD | EV_ONESHOT,
                    fflags: 0,
                    data: 0,
                    udata: std::ptr::null_mut(),
                };
                let mut rc;
                loop {
                    rc = unsafe {
                        kevent(self.kq_fd, &kev, 1, std::ptr::null_mut(), 0, std::ptr::null())
                    };
                    if rc >= 0 {
                        break;
                    }
                    let err = std::io::Error::last_os_error();
                    if err.raw_os_error() == Some(EINTR_NUM) {
                        continue;
                    }
                    let cbs = {
                        let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
                        guard.remove(&(fd, interest))
                    };
                    if let Some(list) = cbs {
                        let msg = format!("kqueue kevent registration failed: {err}");
                        let pool = global_worker_pool();
                        for waiter in list {
                            let m = msg.clone();
                            pool.spawn(move || waiter(Err(m)));
                        }
                    }
                    return;
                }
                write_wake_byte(self.wake_wr);
            }

            pub fn cancel_fd(&self, fd: i32) {
                let mut cancelled = Vec::new();
                {
                    let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(list) = guard.remove(&(fd, Interest::Read)) {
                        cancelled.extend(list);
                    }
                    if let Some(list) = guard.remove(&(fd, Interest::Write)) {
                        cancelled.extend(list);
                    }
                }
                let del_r = Kevent {
                    ident: fd as usize,
                    filter: EVFILT_READ,
                    flags: EV_DELETE,
                    fflags: 0,
                    data: 0,
                    udata: std::ptr::null_mut(),
                };
                let del_w = Kevent {
                    ident: fd as usize,
                    filter: EVFILT_WRITE,
                    flags: EV_DELETE,
                    fflags: 0,
                    data: 0,
                    udata: std::ptr::null_mut(),
                };
                unsafe {
                    kevent(self.kq_fd, &del_r, 1, std::ptr::null_mut(), 0, std::ptr::null());
                    kevent(self.kq_fd, &del_w, 1, std::ptr::null_mut(), 0, std::ptr::null());
                }
                if !cancelled.is_empty() {
                    let pool = global_worker_pool();
                    for cb in cancelled {
                        pool.spawn(move || cb(Err("socket closed".to_string())));
                    }
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub mod backend {
        use super::*;

        const EPOLL_CLOEXEC: c_int = 0o2000000;
        const EPOLL_CTL_ADD: c_int = 1;
        const EPOLL_CTL_DEL: c_int = 2;
        const EPOLL_CTL_MOD: c_int = 3;

        const EPOLLIN: u32 = 0x001;
        const EPOLLOUT: u32 = 0x004;
        const EPOLLERR: u32 = 0x008;
        const EPOLLHUP: u32 = 0x010;
        const EPOLLRDHUP: u32 = 0x2000;
        const EPOLLONESHOT: u32 = 1 << 30;

        #[cfg_attr(target_arch = "x86_64", repr(C, packed))]
        #[cfg_attr(not(target_arch = "x86_64"), repr(C))]
        #[derive(Clone, Copy)]
        struct EpollEvent {
            events: u32,
            data: u64,
        }

        unsafe extern "C" {
            fn epoll_create1(flags: c_int) -> c_int;
            fn epoll_ctl(epfd: c_int, op: c_int, fd: c_int, event: *mut EpollEvent) -> c_int;
            fn epoll_wait(
                epfd: c_int,
                events: *mut EpollEvent,
                maxevents: c_int,
                timeout: c_int,
            ) -> c_int;
        }

        struct EpollState {
            waiters: HashMap<(i32, Interest), Vec<WaiterCb>>,
            masks: HashMap<i32, u32>,
        }

        pub struct Reactor {
            ep_fd: c_int,
            wake_wr: c_int,
            state: Arc<Mutex<EpollState>>,
        }

        impl Default for Reactor {
            fn default() -> Self {
                Self::new()
            }
        }

        impl Reactor {
            pub fn new() -> Self {
                let ep_fd = unsafe { epoll_create1(EPOLL_CLOEXEC) };
                assert!(
                    ep_fd >= 0,
                    "epoll_create1() failed: {}",
                    std::io::Error::last_os_error()
                );
                let (wake_rd, wake_wr) = create_wake_pipe().expect("create wake pipe");
                let mut ev = EpollEvent {
                    events: EPOLLIN,
                    data: wake_rd as u64,
                };
                let rc = unsafe { epoll_ctl(ep_fd, EPOLL_CTL_ADD, wake_rd, &mut ev) };
                assert!(rc >= 0, "epoll wake pipe registration failed");

                let state = Arc::new(Mutex::new(EpollState {
                    waiters: HashMap::new(),
                    masks: HashMap::new(),
                }));
                let state_bg = Arc::clone(&state);

                let _ = std::thread::Builder::new()
                    .name("vitro-epoll-reactor".to_string())
                    .spawn(move || {
                        let mut events = [EpollEvent { events: 0, data: 0 }; 64];
                        loop {
                            let n = unsafe {
                                epoll_wait(ep_fd, events.as_mut_ptr(), events.len() as c_int, -1)
                            };
                            if n < 0 {
                                let err = std::io::Error::last_os_error();
                                if err.raw_os_error() == Some(EINTR_NUM) {
                                    continue;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(1));
                                continue;
                            }
                            for ev in &events[..n as usize] {
                                let fd = ev.data as i32;
                                let ev_bits = ev.events;
                                if fd == wake_rd {
                                    drain_pipe(wake_rd);
                                    continue;
                                }
                                let mut dispatch: Vec<WaiterCb> = Vec::new();
                                {
                                    let mut guard =
                                        state_bg.lock().unwrap_or_else(|p| p.into_inner());
                                    let read_ready = (ev_bits
                                        & (EPOLLIN | EPOLLERR | EPOLLHUP | EPOLLRDHUP))
                                        != 0;
                                    let write_ready =
                                        (ev_bits & (EPOLLOUT | EPOLLERR | EPOLLHUP)) != 0;

                                    if read_ready
                                        && let Some(list) = guard.waiters.remove(&(fd, Interest::Read))
                                    {
                                        dispatch.extend(list);
                                    }
                                    if write_ready
                                        && let Some(list) =
                                            guard.waiters.remove(&(fd, Interest::Write))
                                    {
                                        dispatch.extend(list);
                                    }

                                    let mut remaining = 0u32;
                                    if guard.waiters.contains_key(&(fd, Interest::Read)) {
                                        remaining |= EPOLLIN;
                                    }
                                    if guard.waiters.contains_key(&(fd, Interest::Write)) {
                                        remaining |= EPOLLOUT;
                                    }
                                    if remaining != 0 {
                                        guard.masks.insert(fd, remaining);
                                        let mut mod_ev = EpollEvent {
                                            events: remaining | EPOLLONESHOT,
                                            data: fd as u64,
                                        };
                                        unsafe {
                                            epoll_ctl(ep_fd, EPOLL_CTL_MOD, fd, &mut mod_ev);
                                        }
                                    } else {
                                        guard.masks.remove(&fd);
                                    }
                                }
                                if !dispatch.is_empty() {
                                    let pool = global_worker_pool();
                                    for cb in dispatch {
                                        pool.spawn(move || cb(Ok(())));
                                    }
                                }
                            }
                        }
                    });

                Self {
                    ep_fd,
                    wake_wr,
                    state,
                }
            }

            pub fn register_oneshot(
                &self,
                fd: i32,
                interest: Interest,
                cb: impl FnOnce(Result<(), String>) + Send + 'static,
            ) {
                let bit = match interest {
                    Interest::Read => EPOLLIN,
                    Interest::Write => EPOLLOUT,
                };
                let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                guard.waiters.entry((fd, interest)).or_default().push(Box::new(cb));
                let had_entry = guard.masks.contains_key(&fd);
                let new_mask = guard.masks.get(&fd).copied().unwrap_or(0) | bit;
                let op = if had_entry {
                    EPOLL_CTL_MOD
                } else {
                    EPOLL_CTL_ADD
                };
                let mut ev = EpollEvent {
                    events: new_mask | EPOLLONESHOT,
                    data: fd as u64,
                };
                let rc = unsafe { epoll_ctl(self.ep_fd, op, fd, &mut ev) };
                if rc < 0 {
                    let err = std::io::Error::last_os_error();
                    let cbs = guard.waiters.remove(&(fd, interest));
                    drop(guard);
                    if let Some(list) = cbs {
                        let msg = format!("epoll_ctl failed: {err}");
                        let pool = global_worker_pool();
                        for waiter in list {
                            let m = msg.clone();
                            pool.spawn(move || waiter(Err(m)));
                        }
                    }
                    return;
                }
                guard.masks.insert(fd, new_mask);
                drop(guard);
                write_wake_byte(self.wake_wr);
            }

            pub fn cancel_fd(&self, fd: i32) {
                let mut cancelled = Vec::new();
                {
                    let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(list) = guard.waiters.remove(&(fd, Interest::Read)) {
                        cancelled.extend(list);
                    }
                    if let Some(list) = guard.waiters.remove(&(fd, Interest::Write)) {
                        cancelled.extend(list);
                    }
                    if guard.masks.remove(&fd).is_some() {
                        unsafe {
                            epoll_ctl(self.ep_fd, EPOLL_CTL_DEL, fd, std::ptr::null_mut());
                        }
                    }
                }
                if !cancelled.is_empty() {
                    let pool = global_worker_pool();
                    for cb in cancelled {
                        pool.spawn(move || cb(Err("socket closed".to_string())));
                    }
                }
            }
        }
    }

    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly",
            target_os = "linux"
        ))
    ))]
    pub mod backend {
        use super::*;

        const POLLIN: i16 = 0x001;
        const POLLOUT: i16 = 0x004;
        const POLLERR: i16 = 0x008;
        const POLLHUP: i16 = 0x010;
        const POLLNVAL: i16 = 0x020;

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct PollFd {
            fd: c_int,
            events: i16,
            revents: i16,
        }

        unsafe extern "C" {
            fn poll(fds: *mut PollFd, nfds: usize, timeout: c_int) -> c_int;
        }

        pub struct Reactor {
            wake_wr: c_int,
            waiters: Arc<Mutex<HashMap<(i32, Interest), Vec<WaiterCb>>>>,
        }

        impl Default for Reactor {
            fn default() -> Self {
                Self::new()
            }
        }

        impl Reactor {
            pub fn new() -> Self {
                let (wake_rd, wake_wr) = create_wake_pipe().expect("create wake pipe");
                let waiters: Arc<Mutex<HashMap<(i32, Interest), Vec<WaiterCb>>>> =
                    Arc::new(Mutex::new(HashMap::new()));
                let waiters_bg = Arc::clone(&waiters);

                let _ = std::thread::Builder::new()
                    .name("vitro-poll-reactor".to_string())
                    .spawn(move || loop {
                        let mut fds = vec![PollFd {
                            fd: wake_rd,
                            events: POLLIN,
                            revents: 0,
                        }];
                        {
                            let guard = waiters_bg.lock().unwrap_or_else(|p| p.into_inner());
                            let mut per_fd: HashMap<i32, i16> = HashMap::new();
                            for &(fd, interest) in guard.keys() {
                                let bit = match interest {
                                    Interest::Read => POLLIN,
                                    Interest::Write => POLLOUT,
                                };
                                *per_fd.entry(fd).or_insert(0) |= bit;
                            }
                            for (fd, events) in per_fd {
                                fds.push(PollFd {
                                    fd,
                                    events,
                                    revents: 0,
                                });
                            }
                        }
                        let n = unsafe { poll(fds.as_mut_ptr(), fds.len(), -1) };
                        if n <= 0 {
                            continue;
                        }
                        if (fds[0].revents & POLLIN) != 0 {
                            drain_pipe(wake_rd);
                        }
                        let mut dispatch = Vec::new();
                        {
                            let mut guard = waiters_bg.lock().unwrap_or_else(|p| p.into_inner());
                            for pfd in &fds[1..] {
                                if pfd.revents == 0 {
                                    continue;
                                }
                                let err_bits = POLLERR | POLLHUP | POLLNVAL;
                                if (pfd.revents & (POLLIN | err_bits)) != 0
                                    && let Some(list) = guard.remove(&(pfd.fd, Interest::Read))
                                {
                                    dispatch.extend(list);
                                }
                                if (pfd.revents & (POLLOUT | err_bits)) != 0
                                    && let Some(list) = guard.remove(&(pfd.fd, Interest::Write))
                                {
                                    dispatch.extend(list);
                                }
                            }
                        }
                        if !dispatch.is_empty() {
                            let pool = global_worker_pool();
                            for cb in dispatch {
                                pool.spawn(move || cb(Ok(())));
                            }
                        }
                    });

                Self { wake_wr, waiters }
            }

            pub fn register_oneshot(
                &self,
                fd: i32,
                interest: Interest,
                cb: impl FnOnce(Result<(), String>) + Send + 'static,
            ) {
                {
                    let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
                    guard.entry((fd, interest)).or_default().push(Box::new(cb));
                }
                write_wake_byte(self.wake_wr);
            }

            pub fn cancel_fd(&self, fd: i32) {
                let mut cancelled = Vec::new();
                {
                    let mut guard = self.waiters.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(list) = guard.remove(&(fd, Interest::Read)) {
                        cancelled.extend(list);
                    }
                    if let Some(list) = guard.remove(&(fd, Interest::Write)) {
                        cancelled.extend(list);
                    }
                }
                write_wake_byte(self.wake_wr);
                if !cancelled.is_empty() {
                    let pool = global_worker_pool();
                    for cb in cancelled {
                        pool.spawn(move || cb(Err("socket closed".to_string())));
                    }
                }
            }
        }
    }

    pub use backend::Reactor;
    pub use set_nonblocking as set_fd_nonblocking;
}

#[cfg(unix)]
pub use unix_io::{Reactor, set_fd_nonblocking};

#[cfg(not(unix))]
pub struct Reactor;

#[cfg(not(unix))]
impl Reactor {
    pub fn new() -> Self {
        Self
    }

    pub fn register_oneshot(
        &self,
        _fd: i32,
        _interest: Interest,
        cb: impl FnOnce(Result<(), String>) + Send + 'static,
    ) {
        global_worker_pool().spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1));
            cb(Ok(()));
        });
    }

    pub fn cancel_fd(&self, _fd: i32) {}
}

#[cfg(not(unix))]
pub fn set_fd_nonblocking(_fd: i32, _nonblocking: bool) -> Result<(), String> {
    Ok(())
}

pub fn global_reactor() -> &'static Reactor {
    static REACTOR: OnceLock<Reactor> = OnceLock::new();
    REACTOR.get_or_init(Reactor::new)
}
