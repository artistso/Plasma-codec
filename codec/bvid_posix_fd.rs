module bvid_posix_fd;

const O_RDONLY: i32 = 0;
const O_WRONLY: i32 = 1;
const O_CREAT: i32 = 64;   // Linux x86_64 / arm64; 0x0200 on Darwin/BSD
const O_TRUNC: i32 = 512;  // Linux x86_64 / arm64; 0x0400 on Darwin/BSD

const SEEK_SET: i32 = 0;
const SEEK_END: i32 = 2;
const EINTR: i32 = 4;

extern "C" {
    fn open(path: *const u8, oflag: i32, mode: u32) -> i32;
    fn close(fd: i32) -> i32;
    fn read(fd: i32, buf: *mut u8, count: usize) -> isize;
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn lseek(fd: i32, offset: i64, whence: i32) -> i64;
    fn __errno_location() -> *mut i32; // Linux glibc/Android Bionic; `__error` on Darwin
}

struct PosixFdCtx {
    fd: i32,
    last_errno: i32,
}

fn current_errno() -> i32 {
    unsafe {
        let p: *mut i32 = __errno_location();
        if p == (0 as *mut i32) {
            return 0;
        }
        return *p;
    }
}

/// Opens a `.bvid` path for writing (`0644` permissions), truncating any prior file.
fn open_posix_bvid_write_fd(path_cstr: *const u8, out_ctx: *mut PosixFdCtx) -> bool {
    unsafe {
        let fd: i32 = open(path_cstr, O_WRONLY | O_CREAT | O_TRUNC, 420); // 0o644 = 420
        if fd < 0 {
            (*out_ctx).fd = -1;
            (*out_ctx).last_errno = current_errno();
            return false;
        }
        (*out_ctx).fd = fd;
        (*out_ctx).last_errno = 0;
    }
    return true;
}

/// Opens an existing `.bvid` path read-only and returns its exact byte length
/// in `*out_file_size` while leaving the descriptor rewound to offset 0.
fn open_posix_bvid_read_fd(
    path_cstr: *const u8,
    out_ctx: *mut PosixFdCtx,
    out_file_size: &mut u64,
) -> bool {
    unsafe {
        let fd: i32 = open(path_cstr, O_RDONLY, 0);
        if fd < 0 {
            (*out_ctx).fd = -1;
            (*out_ctx).last_errno = current_errno();
            return false;
        }
        let end_off: i64 = lseek(fd, 0, SEEK_END);
        if end_off < 0 || lseek(fd, 0, SEEK_SET) != 0 {
            let err: i32 = current_errno();
            let _ = close(fd);
            (*out_ctx).fd = -1;
            (*out_ctx).last_errno = err;
            return false;
        }
        (*out_ctx).fd = fd;
        (*out_ctx).last_errno = 0;
        *out_file_size = end_off as u64;
    }
    return true;
}

fn close_posix_bvid_fd(ctx: *mut PosixFdCtx) -> bool {
    unsafe {
        if (*ctx).fd < 0 {
            return true;
        }
        let rc: i32 = close((*ctx).fd);
        (*ctx).last_errno = if rc < 0 { current_errno() } else { 0 };
        (*ctx).fd = -1;
        return rc == 0;
    }
}

/// `ByteWriteFn` implementation over POSIX `write(2)` with `EINTR` retry.
fn posix_fd_write_cb(raw_ctx: *mut u8, data: &[u8]) -> i64 {
    let ctx: *mut PosixFdCtx = raw_ctx as *mut PosixFdCtx;
    unsafe {
        if (*ctx).fd < 0 {
            return -1;
        }
        if data.len() == 0 {
            return 0;
        }
        loop {
            let n: isize = write((*ctx).fd, &data[0], data.len());
            if n < 0 {
                let err: i32 = current_errno();
                if err == EINTR {
                    continue;
                }
                (*ctx).last_errno = err;
                return -1;
            }
            (*ctx).last_errno = 0;
            return n as i64;
        }
    }
}

/// `ByteReadFn` implementation over POSIX `read(2)` with `EINTR` retry.
fn posix_fd_read_cb(raw_ctx: *mut u8, dst: &mut [u8]) -> i64 {
    let ctx: *mut PosixFdCtx = raw_ctx as *mut PosixFdCtx;
    unsafe {
        if (*ctx).fd < 0 {
            return -1;
        }
        if dst.len() == 0 {
            return 0;
        }
        loop {
            let n: isize = read((*ctx).fd, &mut dst[0], dst.len());
            if n < 0 {
                let err: i32 = current_errno();
                if err == EINTR {
                    continue;
                }
                (*ctx).last_errno = err;
                return -1;
            }
            (*ctx).last_errno = 0;
            return n as i64;
        }
    }
}

/// `ByteSeekFn` implementation over 64-bit POSIX `lseek(2)` (`SEEK_SET`).
fn posix_fd_seek_cb(raw_ctx: *mut u8, byte_offset: u64) -> bool {
    let ctx: *mut PosixFdCtx = raw_ctx as *mut PosixFdCtx;
    unsafe {
        if (*ctx).fd < 0 || byte_offset > 0x7FFFFFFFFFFFFFFF {
            return false;
        }
        let target: i64 = byte_offset as i64;
        let landed: i64 = lseek((*ctx).fd, target, SEEK_SET);
        if landed != target {
            (*ctx).last_errno = current_errno();
            return false;
        }
        (*ctx).last_errno = 0;
        return true;
    }
}
