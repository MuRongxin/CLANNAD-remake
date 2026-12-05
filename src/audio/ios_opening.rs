use std::{
    ffi::{CString, c_char},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};

unsafe extern "C" {
    fn clannad_opening_read(path: *const c_char, data: *mut *mut u8, len: *mut usize) -> i32;
    fn clannad_opening_free(data: *mut u8);
}

pub(super) fn read(path: &Path, probe: bool) -> io::Result<Vec<u8>> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let mut data = ptr::null_mut();
    let mut len = 0;
    let output = if probe {
        ptr::null_mut()
    } else {
        &mut data as *mut _
    };
    if unsafe { clannad_opening_read(path.as_ptr(), output, &mut len) } != 0 {
        return Err(io::Error::other("无法解码原版影片的 WMAv2 音轨"));
    }
    if probe {
        return Ok(Vec::new());
    }
    // FFmpeg owns this allocation until we return it to the same allocator.
    let wav = unsafe { std::slice::from_raw_parts(data, len) }.to_vec();
    unsafe { clannad_opening_free(data) };
    Ok(wav)
}
