// Anka Browser - Sıfır Rust Bağımlılıklı Brotli (`Content-Encoding: br`, RFC 7932) Açıcısı
// - Linux'ta sistemdeki `libbrotlidec.so.1` kütüphanesini `dlopen` + `dlsym` ile yükleyerek tam
//   RFC 7932 (statik sözlük + Huffman + LZ77) akışlarını çözer; `-dev` paketi gerektirmez.
// - Platform bağımsız saf Rust yedek çözücü ise uncompressed RFC 7932 meta-bloklarını her OS'te açar.

const MAX_BROTLI_OUTPUT: usize = 16 * 1024 * 1024;

#[cfg(not(windows))]
mod linux_brotli {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    use super::MAX_BROTLI_OUTPUT;

    const RTLD_NOW: c_int = 2;
    const BROTLI_DECODER_RESULT_SUCCESS: c_int = 1;
    const BROTLI_DECODER_RESULT_NEEDS_MORE_OUTPUT: c_int = 3;

    type BrotliState = c_void;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    struct BrotliDecApi {
        create_instance:
            unsafe extern "C" fn(*const c_void, *const c_void, *mut c_void) -> *mut BrotliState,
        decompress_stream: unsafe extern "C" fn(
            *mut BrotliState,
            *mut usize,
            *mut *const u8,
            *mut usize,
            *mut *mut u8,
            *mut usize,
        ) -> c_int,
        destroy_instance: unsafe extern "C" fn(*mut BrotliState),
    }

    unsafe impl Send for BrotliDecApi {}
    unsafe impl Sync for BrotliDecApi {}

    static BROTLI_API: OnceLock<Option<BrotliDecApi>> = OnceLock::new();

    unsafe fn load_sym<T>(handle: *mut c_void, name: &CStr) -> Option<T> {
        let ptr = unsafe { dlsym(handle, name.as_ptr()) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy(&ptr) })
        }
    }

    fn brotli_api() -> Option<&'static BrotliDecApi> {
        BROTLI_API
            .get_or_init(|| unsafe {
                let candidates: &[&CStr] = &[c"libbrotlidec.so.1", c"libbrotlidec.so"];
                let mut handle = null_mut();
                for name in candidates {
                    handle = dlopen(name.as_ptr(), RTLD_NOW);
                    if !handle.is_null() {
                        break;
                    }
                }
                if handle.is_null() {
                    return None;
                }
                Some(BrotliDecApi {
                    create_instance: load_sym(handle, c"BrotliDecoderCreateInstance")?,
                    decompress_stream: load_sym(handle, c"BrotliDecoderDecompressStream")?,
                    destroy_instance: load_sym(handle, c"BrotliDecoderDestroyInstance")?,
                })
            })
            .as_ref()
    }

    struct BrotliGuard<'a> {
        api: &'a BrotliDecApi,
        state: *mut BrotliState,
    }

    impl Drop for BrotliGuard<'_> {
        fn drop(&mut self) {
            if !self.state.is_null() {
                unsafe {
                    (self.api.destroy_instance)(self.state);
                }
            }
        }
    }

    pub(crate) fn is_available() -> bool {
        brotli_api().is_some()
    }

    pub(crate) fn decode_stream(input: &[u8]) -> Option<Vec<u8>> {
        let api = brotli_api()?;
        unsafe {
            let state = (api.create_instance)(null(), null(), null_mut());
            if state.is_null() {
                return None;
            }
            let _guard = BrotliGuard { api, state };

            let mut avail_in = input.len();
            let mut next_in = input.as_ptr();
            let mut total_out = 0usize;
            let mut out = Vec::new();
            let mut chunk = vec![0u8; 16 * 1024];

            loop {
                let mut avail_out = chunk.len();
                let mut next_out = chunk.as_mut_ptr();
                let res = (api.decompress_stream)(
                    state,
                    &mut avail_in,
                    &mut next_in,
                    &mut avail_out,
                    &mut next_out,
                    &mut total_out,
                );
                let produced = chunk.len() - avail_out;
                if produced > 0 {
                    if out.len() + produced > MAX_BROTLI_OUTPUT {
                        return None;
                    }
                    out.extend_from_slice(&chunk[..produced]);
                }
                if res == BROTLI_DECODER_RESULT_SUCCESS {
                    return Some(out);
                }
                if res == BROTLI_DECODER_RESULT_NEEDS_MORE_OUTPUT {
                    continue;
                }
                return None;
            }
        }
    }
}

/// LSB-öncelikli saf Rust Brotli bit okuyucu:
struct BrBitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u8,
}

impl<'a> BrBitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn read_bits(&mut self, n: u8) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        while self.bit_count < n {
            if self.byte_pos >= self.data.len() {
                return None;
            }
            self.bit_buf |= (self.data[self.byte_pos] as u64) << self.bit_count;
            self.byte_pos += 1;
            self.bit_count += 8;
        }
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Some(val)
    }

    fn align_to_byte(&mut self) -> bool {
        let rem = self.bit_count % 8;
        if rem != 0 {
            let Some(pad) = self.read_bits(rem) else {
                return false;
            };
            if pad != 0 {
                return false;
            }
        }
        true
    }

    fn read_aligned_byte(&mut self) -> Option<u8> {
        Some(self.read_bits(8)? as u8)
    }
}

/// RFC 7932 Bölüm 9.1 WBITS pencere boyutu kodunu okur (`10..=24` -> `(1 << wbits) - 16`).
fn read_wbits(r: &mut BrBitReader<'_>) -> Option<u8> {
    if r.read_bits(1)? == 0 {
        return Some(16);
    }
    let n = r.read_bits(3)?;
    if n != 0 {
        return Some(17 + n as u8);
    }
    let m = r.read_bits(3)?;
    if m == 0 {
        return Some(17);
    }
    Some(8 + m as u8)
}

/// Saf Rust RFC 7932 sıkıştırılmamış (`ISUNCOMPRESSED`) ve boş meta-blok açıcısı:
pub fn decode_brotli_uncompressed_fallback(input: &[u8]) -> Option<Vec<u8>> {
    if input.is_empty() {
        return None;
    }
    let mut r = BrBitReader::new(input);
    let _wbits = read_wbits(&mut r)?;
    let mut out = Vec::new();

    loop {
        let is_last = r.read_bits(1)? == 1;
        if is_last && r.read_bits(1)? == 1 {
            // ISEMPTY: boş bitiş meta-bloğu
            break;
        }
        let mnibbles_code = r.read_bits(2)?;
        if mnibbles_code == 3 {
            // Metadata meta-bloğu: WSKIP / MSKIPLEN
            if r.read_bits(1)? != 0 {
                return None;
            }
            let mskipbytes = r.read_bits(2)? as usize;
            let mut skip_len = 0usize;
            if mskipbytes > 0 {
                let b_len = r.read_bits((mskipbytes * 8) as u8)? as usize;
                skip_len = b_len + 1;
            }
            if !r.align_to_byte() {
                return None;
            }
            for _ in 0..skip_len {
                let _ = r.read_aligned_byte()?;
            }
            if is_last {
                break;
            }
            continue;
        }

        let mnibbles = mnibbles_code as usize + 4;
        let mlen_minus_1 = r.read_bits((mnibbles * 4) as u8)? as usize;
        let mlen = mlen_minus_1 + 1;
        if out.len() + mlen > MAX_BROTLI_OUTPUT {
            return None;
        }

        if !is_last {
            let is_uncompressed = r.read_bits(1)? == 1;
            if !is_uncompressed {
                return None;
            }
        } else {
            // RFC 7932'de sıkıştırılmamış meta-bloklar ISLAST=0 ile gelir (sonrasında boş ISEMPTY=1 bloğu bulunur)
            return None;
        }

        if !r.align_to_byte() {
            return None;
        }
        for _ in 0..mlen {
            out.push(r.read_aligned_byte()?);
        }
    }

    Some(out)
}

/// Sistemde `libbrotlidec` (veya Windows dışı dinamik çözücü) etkinse `Accept-Encoding: br`
/// tanıtımının güvenli olup olmadığını döndürür.
pub fn is_brotli_supported() -> bool {
    #[cfg(not(windows))]
    {
        linux_brotli::is_available()
    }
    #[cfg(windows)]
    {
        false
    }
}

/// `Content-Encoding: br` akışını açar: Linux'ta tam RFC 7932 (`libbrotlidec`), bulunamazsa
/// saf Rust uncompressed RFC 7932 yedeği dener.
pub fn decompress_brotli(input: &[u8]) -> Option<Vec<u8>> {
    if input.is_empty() {
        return Some(Vec::new());
    }
    #[cfg(not(windows))]
    if let Some(decoded) = linux_brotli::decode_stream(input) {
        return Some(decoded);
    }
    decode_brotli_uncompressed_fallback(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_saf_rust_brotli_uncompressed_metablok() {
        // WBITS=16 (bit: 0)
        // Meta-block 1: ISLAST=0 (bit 0), MNIBBLES=0 (4 nibble = 16 bit), MLEN-1=4 (5 bayt),
        // ISUNCOMPRESSED=1 -> byte align -> "HELLO"
        // Meta-block 2: ISLAST=1, ISEMPTY=1 -> son.
        // Bit sırası (LSB-first):
        // Byte 0: WBITS(0) + ISLAST(0) + MNIBBLES(00) + MLEN[3..0](0100) = 0b0100_0000 = 0x40
        // Byte 1: MLEN[11..4](0000_0000) = 0x00
        // Byte 2: MLEN[15..12](0000) + ISUNCOMPRESSED(1) + pad(000) = 0b0001_0000 = 0x10
        // Bytes 3..7: b"HELLO"
        // Byte 8: ISLAST=1 + ISEMPTY=1 = 0b0000_0011 = 0x03
        let stream = [0x40, 0x00, 0x10, b'H', b'E', b'L', b'L', b'O', 0x03];
        let out = decode_brotli_uncompressed_fallback(&stream).expect("uncompressed br acilmali");
        assert_eq!(out, b"HELLO");
    }

    #[cfg(not(windows))]
    #[test]
    fn test_brotli_tam_rfc7932_ornek_akisi() {
        if !is_brotli_supported() {
            return;
        }
        // RFC 7932 `brotli -c` çıktısı:
        // "<html><body><h1>Anka Brotli v0.6.0</h1><p>Merhaba dunya! Merhaba dunya! Merhaba dunya!</p></body></html>"
        let encoded: [u8; 72] = [
            31, 103, 0, 248, 141, 212, 70, 247, 79, 54, 106, 189, 165, 122, 161, 248, 147, 244, 66,
            87, 194, 141, 237, 198, 48, 195, 38, 125, 98, 92, 154, 144, 66, 196, 33, 75, 11, 192,
            10, 48, 38, 241, 98, 136, 223, 179, 206, 143, 38, 16, 246, 60, 189, 194, 163, 156, 37,
            70, 29, 47, 177, 108, 149, 36, 144, 239, 248, 98, 128, 96, 92, 20,
        ];
        let decoded = decompress_brotli(&encoded).expect("Brotli akisi acilmali");
        assert_eq!(
            decoded,
            b"<html><body><h1>Anka Brotli v0.6.0</h1><p>Merhaba dunya! Merhaba dunya! Merhaba dunya!</p></body></html>"
        );
    }
}
