//! Raw Deflate profile measured against Excel's individual ZIP members.
use libz_sys as z;
use std::{
    ffi::c_void,
    io::{self, Write},
    ptr::null_mut,
};

unsafe extern "C" fn allocate(_: *mut c_void, count: u32, size: u32) -> *mut c_void {
    // SAFETY: calloc checks the multiplication and returns null on failure.
    unsafe { libc::calloc(count as usize, size as usize) }
}

unsafe extern "C" fn free(_: *mut c_void, p: *mut c_void) {
    // SAFETY: zlib releases only pointers obtained through allocate.
    unsafe { libc::free(p) }
}

pub(super) struct Deflater {
    // zlib's internal state points back to this address until deflateEnd.
    stream: Box<z::z_stream>,
    buffer: Vec<u8>,
}

impl Deflater {
    pub(super) fn new() -> io::Result<Self> {
        let mut stream = Box::new(z::z_stream {
            next_in: null_mut(),
            avail_in: 0,
            total_in: 0,
            next_out: null_mut(),
            avail_out: 0,
            total_out: 0,
            msg: null_mut(),
            state: null_mut(),
            zalloc: allocate,
            zfree: free,
            opaque: null_mut(),
            data_type: 0,
            adler: 0,
            reserved: 0,
        });
        // SAFETY: initialized z_stream, matching allocator pair and ABI.
        let rc = unsafe {
            z::deflateInit2_(
                &mut *stream,
                1,
                z::Z_DEFLATED,
                -15,
                7,
                z::Z_DEFAULT_STRATEGY,
                z::zlibVersion(),
                size_of::<z::z_stream>() as i32,
            )
        };
        check(rc)?;
        let mut result = Self {
            stream,
            buffer: vec![0; 64 << 10],
        };
        // SAFETY: initialized stream, exclusively borrowed. Use the fast
        // match finder but allow a longer chain and full-length matches.
        check(unsafe { z::deflateTune(&mut *result.stream, 4, 4, 258, 16) })?;
        Ok(result)
    }

    pub(super) fn push(&mut self, data: &[u8], out: &mut impl Write) -> io::Result<()> {
        for chunk in data.chunks(u32::MAX as usize) {
            self.run(chunk, z::Z_NO_FLUSH, out)?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self, out: &mut impl Write) -> io::Result<()> {
        // Excel aligns the last data block before ending the raw stream.
        // Do this exactly once per member, independent of input chunking.
        self.run(&[], z::Z_SYNC_FLUSH, out)?;
        self.run(&[], z::Z_FINISH, out)
    }

    fn run(&mut self, input: &[u8], flush: i32, out: &mut impl Write) -> io::Result<()> {
        let s = &mut *self.stream;
        s.next_in = input.as_ptr().cast_mut();
        s.avail_in = input.len() as u32;
        loop {
            s.next_out = self.buffer.as_mut_ptr();
            s.avail_out = self.buffer.len() as u32;
            // SAFETY: both slices remain live for the call. deflate only reads
            // next_in and writes at most avail_out bytes into the owned buffer.
            let rc = unsafe { z::deflate(s, flush) };
            let n = self.buffer.len() - s.avail_out as usize;
            if rc != z::Z_STREAM_END {
                check(rc)?;
            }
            out.write_all(&self.buffer[..n])?;
            if rc == z::Z_STREAM_END
                || (s.avail_in == 0
                    && flush != z::Z_FINISH
                    && (flush == z::Z_NO_FLUSH || s.avail_out != 0))
            {
                s.next_in = null_mut();
                s.next_out = null_mut();
                return Ok(());
            }
        }
    }
}

fn check(rc: i32) -> io::Result<()> {
    if rc != z::Z_OK {
        return Err(io::Error::other(format!("Excel Deflate failed ({rc})")));
    }
    Ok(())
}

impl Drop for Deflater {
    fn drop(&mut self) {
        // SAFETY: exactly one call for every successful initialization.
        unsafe { z::deflateEnd(&mut *self.stream) };
    }
}
