//! 纯 Rust 零依赖流式 MD5 (RFC 1321) 与 SHA-256 (FIPS 180-4) 摘要计算与快速头中尾采样。

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// 单遍流式读取计算出的 MD5（32 位小写十六进制）与 SHA-256（64 位小写十六进制）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileDigests {
    pub(crate) md5: String,
    pub(crate) sha256: String,
}

const MD5_SHIFTS: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
    5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20,
    4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
    6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// 流式 RFC 1321 MD5 摘要器。
pub(crate) struct Md5Hasher {
    state: [u32; 4],
    total_bytes: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Md5Hasher {
    pub(crate) fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            total_bytes: 0,
            buf: [0u8; 64],
            buf_len: 0,
        }
    }

    fn compress(state: &mut [u32; 4], block: &[u8; 64]) {
        let mut m = [0u32; 16];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            m[i] = u32::from_le_bytes(*chunk);
        }
        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | ((!b) & d), i)
            } else if i < 32 {
                ((d & b) | ((!d) & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | (!d)), (7 * i) % 16)
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a
                .wrapping_add(f)
                .wrapping_add(MD5_K[i])
                .wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(MD5_SHIFTS[i]));
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &blk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub(crate) fn finalize_hex(mut self) -> String {
        let total_bits = self.total_bytes.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            Self::compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&total_bits.to_le_bytes());
        Self::compress(&mut self.state, &self.buf);

        let mut out = String::with_capacity(32);
        for w in self.state {
            for byte in w.to_le_bytes() {
                out.push_str(&format!("{:02x}", byte));
            }
        }
        out
    }
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// 流式 FIPS 180-4 SHA-256 摘要器。
pub(crate) struct Sha256Hasher {
    state: [u32; 8],
    total_bytes: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Sha256Hasher {
    pub(crate) fn new() -> Self {
        Self {
            state: [
                0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
                0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
            ],
            total_bytes: 0,
            buf: [0u8; 64],
            buf_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &blk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub(crate) fn finalize_hex(mut self) -> String {
        let total_bits = self.total_bytes.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            Self::compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&total_bits.to_be_bytes());
        Self::compress(&mut self.state, &self.buf);

        let mut out = String::with_capacity(64);
        for w in self.state {
            for byte in w.to_be_bytes() {
                out.push_str(&format!("{:02x}", byte));
            }
        }
        out
    }
}

/// 单遍流式读取文件并同时计算 MD5 与 SHA-256（支持外部取消与实时进度回调）。
pub(crate) fn compute_file_digests(
    path: &Path,
    cancel: &AtomicBool,
    mut on_bytes: impl FnMut(u64),
) -> Result<FileDigests, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| crate::tf!("读取文件属性失败（{}）：{}", path.display(), e))?;
    if !meta.is_file() {
        return Err(crate::tf!("目标不是普通文件（{}）", path.display()));
    }
    let mut f = std::fs::File::open(path)
        .map_err(|e| crate::tf!("打开文件失败（{}）：{}", path.display(), e))?;
    let mut md5 = Md5Hasher::new();
    let mut sha256 = Sha256Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total_read = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::i18n::t("已取消文件内容校验").to_string());
        }
        let n = match f.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(crate::tf!("读取文件失败（{}）：{}", path.display(), e)),
        };
        if n == 0 {
            break;
        }
        let slice = &buf[..n];
        md5.update(slice);
        sha256.update(slice);
        total_read = total_read.saturating_add(n as u64);
        on_bytes(total_read);
    }
    Ok(FileDigests {
        md5: md5.finalize_hex(),
        sha256: sha256.finalize_hex(),
    })
}

/// 读取文件头/中/尾各 64 KiB 采样指纹，供目录批量查重先剔除明显不同的同大小文件，避免无效全盘哈希。
pub(crate) type QuickFileFingerprint = (Vec<u8>, Vec<u8>, Vec<u8>);

pub(crate) fn quick_file_fingerprint(p: &Path, size: u64) -> Option<QuickFileFingerprint> {
    const CHUNK: usize = 64 * 1024;
    let mut f = std::fs::File::open(p).ok()?;
    let meta = f.metadata().ok()?;
    if !meta.is_file() || meta.len() != size {
        return None;
    }
    let head_len = size.min(CHUNK as u64) as usize;
    let mut head = vec![0u8; head_len];
    f.read_exact(&mut head).ok()?;
    let mid = if size > (CHUNK as u64) * 2 {
        let mid_off = (size / 2).saturating_sub((CHUNK / 2) as u64);
        f.seek(SeekFrom::Start(mid_off)).ok()?;
        let mut buf = vec![0u8; CHUNK];
        f.read_exact(&mut buf).ok()?;
        buf
    } else {
        Vec::new()
    };
    let tail = if size > CHUNK as u64 {
        f.seek(SeekFrom::Start(size - CHUNK as u64)).ok()?;
        let mut buf = vec![0u8; CHUNK];
        f.read_exact(&mut buf).ok()?;
        buf
    } else {
        Vec::new()
    };
    Some((head, mid, tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash_bytes(data: &[u8]) -> FileDigests {
        let mut m = Md5Hasher::new();
        let mut s = Sha256Hasher::new();
        // 按奇数步长分段 update，顺便验证跨 64B 块缓冲拼接逻辑
        for chunk in data.chunks(13) {
            m.update(chunk);
            s.update(chunk);
        }
        FileDigests {
            md5: m.finalize_hex(),
            sha256: s.finalize_hex(),
        }
    }

    #[test]
    fn test_md5_and_sha256_standard_vectors() {
        let d0 = hash_bytes(b"");
        assert_eq!(d0.md5, "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            d0.sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let d1 = hash_bytes(b"abc");
        assert_eq!(d1.md5, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            d1.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let d2 = hash_bytes(b"message digest");
        assert_eq!(d2.md5, "f96b697d7cb7938d525a2f31aaf161d0");

        let d3 = hash_bytes(b"abcdefghijklmnopqrstuvwxyz");
        assert_eq!(d3.md5, "c3fcd3d76192e4007dfb496cca67e13b");

        // 多块精确边界（>= 2 个 64B 块，测试 56B 边界翻转）
        let long_in = vec![b'a'; 1000];
        let d4 = hash_bytes(&long_in);
        assert_eq!(d4.md5, "cabe45dcc9ae5b66ba86600cca6b8ba8");
        assert_eq!(
            d4.sha256,
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn test_compute_file_digests_streaming_and_cancel() {
        let p = std::env::temp_dir().join(format!(
            "ai_launcher_hash_test_{}.bin",
            std::process::id()
        ));
        let payload = vec![0x5au8; 256 * 1024 + 17];
        std::fs::write(&p, &payload).unwrap();

        let cancel_no = AtomicBool::new(false);
        let mut reported = 0u64;
        let got = compute_file_digests(&p, &cancel_no, |b| reported = b).unwrap();
        assert_eq!(reported, payload.len() as u64);
        assert_eq!(got, hash_bytes(&payload));

        let cancel_yes = AtomicBool::new(true);
        assert!(compute_file_digests(&p, &cancel_yes, |_| {}).is_err());

        // Round 8 回归：quick_file_fingerprint 在文件实际大小与入参不一致时应返回 None
        assert!(quick_file_fingerprint(&p, payload.len() as u64).is_some());
        assert!(quick_file_fingerprint(&p, (payload.len() as u64) - 1).is_none());

        let _ = std::fs::remove_file(&p);
    }
}
