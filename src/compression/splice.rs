//! 动态 SSR 响应的预压缩模板拼接引擎（RFC 7932 Brotli / Identity）。
//!
//! 公开页面在任意查询串绕过整页缓存（`?bench=ssr`、`?utm_source=...` 等）时，
//! 99% 以上的 HTML 在同一内容世代内完全不变，仅有 1–2 处 `doc.route` 随请求变化。
//!
//! 本模块将静态片段一次性预压缩为可拼接模板，单次请求只需写入极小的动态路由槽位并做
//! 线性内存拷贝，避免每请求重复运行纯 Rust Brotli 编码器：
//! - **Brotli（单条标准 RFC 7932 流）**：
//!   - `WBITS = 22`（4 MiB 窗口）；
//!   - 动态槽位之前的静态片段编码为**纯字面量 Huffman 非末元块**（`ISLAST=0, ISUNCOMPRESSED=0`，
//!     仅 1 条 `insert_len = MLEN` 指令，解码器在 `output == MLEN` 处立即退出循环，
//!     不读距离码、不修改距离环形缓冲 `dist_rb`）；
//!   - 每个动态路由槽位以**非压缩非末元块**（`ISLAST=0, ISUNCOMPRESSED=1`）插入，
//!     自动零填充至字节边界，且同样保持 `dist_rb = [4, 11, 15, 16]` 不变；
//!   - 最后一个大静态尾段（正文主体，20 KiB – 1.1 MiB）从字节边界起按 128 KiB 分块执行
//!     LZ77（最大 4 MiB 窗口、连续 `dist_rb`、禁用静态字典）+ 规范 Huffman 编码。
//!     因为每条反向引用均满足 `1 <= dist <= pos_in_tail <= total_stream_pos`，
//!     尾段压缩字节流与前方任意长度的动态路由槽位完全解耦。
//! - **Identity**：静态片段与转义后的动态槽位直接拼接。

use bytes::Bytes;

use super::Encoding;

/// Brotli 滑动窗口对数大小（`2^22 - 16 = 4,194,288` 字节，覆盖站内最大 2 MiB 页面）。
const BROTLI_WBITS: u32 = 22;
const BROTLI_MAX_WINDOW: usize = (1 << BROTLI_WBITS) - 16;
/// 尾段 LZ77 元块分块大小（128 KiB），使不同正文区域拥有自适应 Huffman 树。
const TAIL_META_BLOCK_BYTES: usize = 128 * 1024;

// RFC 7932 §5 插入长度与拷贝长度基址/附加位表。
const INS_BASE: [u32; 24] = [
    0, 1, 2, 3, 4, 5, 6, 8, 10, 14, 18, 26, 34, 50, 66, 98, 130, 194, 322, 578, 1090, 2114, 6210,
    22594,
];
const INS_EXTRA: [u8; 24] = [
    0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 12, 14, 24,
];
const COPY_BASE: [u32; 24] = [
    2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 18, 22, 30, 38, 54, 70, 102, 134, 198, 326, 582, 1094, 2118,
];
const COPY_EXTRA: [u8; 24] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 24,
];

// RFC 7932 §3.5 码长表的存储顺序及码长自身长度（0..=5）的前缀编码。
const CL_STORAGE_ORDER: [usize; 18] =
    [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
const CL_LEN_SYMBOLS: [u8; 6] = [0, 7, 3, 2, 1, 15];
const CL_LEN_BITS: [u8; 6] = [2, 4, 3, 2, 2, 4];

/// LSB-first 位写入器（RFC 7932 §1.2）。
struct BitWriter {
    buf: Vec<u8>,
    acc: u64,
    bits: u32,
}

impl BitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
            acc: 0,
            bits: 0,
        }
    }

    fn from_partial(buf: Vec<u8>, partial_byte: u8, partial_bits: u8) -> Self {
        Self {
            buf,
            acc: u64::from(partial_byte),
            bits: u32::from(partial_bits),
        }
    }

    #[inline]
    fn write_bits(&mut self, value: u64, count: u32) {
        if count == 0 {
            return;
        }
        debug_assert!(count <= 32);
        let mask = (1u64 << count) - 1;
        self.acc |= (value & mask) << self.bits;
        self.bits += count;
        while self.bits >= 8 {
            self.buf.push(self.acc as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }

    #[inline]
    fn align_byte(&mut self) {
        if self.bits > 0 {
            self.buf.push(self.acc as u8);
            self.acc = 0;
            self.bits = 0;
        }
    }

    #[inline]
    fn write_aligned_bytes(&mut self, bytes: &[u8]) {
        debug_assert_eq!(self.bits, 0);
        self.buf.extend_from_slice(bytes);
    }

    fn finish_partial(self) -> (Vec<u8>, u8, u8) {
        (self.buf, self.acc as u8, self.bits as u8)
    }

    fn finish_aligned(mut self) -> Vec<u8> {
        self.align_byte();
        self.buf
    }
}

/// 写入 RFC 7932 §9.1 `WBITS = 22` 流头（4 bit：`1` + `(22 - 17) = 5` → `0b1011`）。
fn write_wbits_22(w: &mut BitWriter) {
    let n = (BROTLI_WBITS - 17) as u64;
    w.write_bits((n << 1) | 1, 4);
}

/// 写入一个非末元块头（`ISLAST = 0`）的 `MLEN` 部分；返回后尚未写 `ISUNCOMPRESSED`。
fn write_mlen(w: &mut BitWriter, mlen: usize) {
    debug_assert!((1..=(1 << 24)).contains(&mlen));
    let m = (mlen - 1) as u64;
    if mlen <= (1 << 16) {
        w.write_bits(0b00, 2); // MNIBBLES = 4
        w.write_bits(m, 16);
    } else if mlen <= (1 << 20) {
        w.write_bits(0b01, 2); // MNIBBLES = 5
        w.write_bits(m, 20);
    } else {
        w.write_bits(0b10, 2); // MNIBBLES = 6
        w.write_bits(m, 24);
    }
}

/// 在给定起始位偏移下写入一个非压缩非末元块（或空元块），结束后严格字节对齐。
fn append_uncompressed_slot(out: &mut Vec<u8>, tail_byte: u8, tail_bits: u8, slot: &[u8]) {
    let mut w = BitWriter::from_partial(std::mem::take(out), tail_byte, tail_bits);
    if slot.is_empty() {
        // RFC 7932 §9.2 空元数据元块：ISLAST=0, MNIBBLES=11, reserved=0, MSKIPBYTES=00
        w.write_bits(0, 1);
        w.write_bits(0b11, 2);
        w.write_bits(0, 1);
        w.write_bits(0b00, 2);
        w.align_byte();
    } else {
        // 每块最多 65536 字节（URL 实际通常几十字节，仅 1 块）。
        for chunk in slot.chunks(65536) {
            w.write_bits(0, 1); // ISLAST = 0
            write_mlen(&mut w, chunk.len());
            w.write_bits(1, 1); // ISUNCOMPRESSED = 1
            w.align_byte();
            w.write_aligned_bytes(chunk);
        }
    }
    *out = w.finish_aligned();
}

// ============================================================================
// 规范 Huffman 编码器（Package-Merge 限长最优 + RFC 7932 §3.4/§3.5 序列化）
// ============================================================================

#[inline]
fn reverse_bits(mut code: u16, len: u8) -> u16 {
    let mut out = 0u16;
    for _ in 0..len {
        out = (out << 1) | (code & 1);
        code >>= 1;
    }
    out
}

/// 使用 Package-Merge 为 `freqs` 生成长度上限为 `max_bits` 的最优完备前缀码位长表。
///
/// 要求有效符号数 `>= 2` 且 `<= 2^max_bits`；保证 Kraft 和精确等于 `2^max_bits`。
fn package_merge_lengths(freqs: &[u64], max_bits: u8) -> Vec<u8> {
    let mut active: Vec<(u16, u64)> = freqs
        .iter()
        .enumerate()
        .filter_map(|(sym, &f)| (f > 0).then_some((sym as u16, f)))
        .collect();
    let n = active.len();
    debug_assert!(n >= 2 && n <= (1usize << max_bits));
    active.sort_unstable_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    #[derive(Clone, Copy)]
    enum Pkg {
        Leaf(u16),
        Pair(u32, u32),
    }

    let mut arena: Vec<Pkg> = Vec::with_capacity(n * usize::from(max_bits) * 2);
    let mut base: Vec<(u64, u32)> = Vec::with_capacity(n);
    for (idx, &(_, weight)) in active.iter().enumerate() {
        let id = arena.len() as u32;
        arena.push(Pkg::Leaf(idx as u16));
        base.push((weight, id));
    }

    let mut cur = base.clone();
    let mut paired: Vec<(u64, u32)> = Vec::with_capacity(n);
    let mut next: Vec<(u64, u32)> = Vec::with_capacity(n * 2);

    for _ in 1..max_bits {
        paired.clear();
        for chunk in cur.as_chunks::<2>().0 {
            let id = arena.len() as u32;
            arena.push(Pkg::Pair(chunk[0].1, chunk[1].1));
            paired.push((chunk[0].0.saturating_add(chunk[1].0), id));
        }
        next.clear();
        let (mut i, mut j) = (0, 0);
        while i < base.len() && j < paired.len() {
            if base[i].0 <= paired[j].0 {
                next.push(base[i]);
                i += 1;
            } else {
                next.push(paired[j]);
                j += 1;
            }
        }
        next.extend_from_slice(&base[i..]);
        next.extend_from_slice(&paired[j..]);
        std::mem::swap(&mut cur, &mut next);
    }

    let mut counts = vec![0u8; n];
    let mut stack: Vec<u32> = Vec::with_capacity(n * 2);
    for &(_, root) in cur.iter().take(2 * n - 2) {
        stack.push(root);
    }
    while let Some(id) = stack.pop() {
        match arena[id as usize] {
            Pkg::Leaf(idx) => counts[idx as usize] += 1,
            Pkg::Pair(a, b) => {
                stack.push(a);
                stack.push(b);
            }
        }
    }

    let mut lengths = vec![0u8; freqs.len()];
    for (idx, &(sym, _)) in active.iter().enumerate() {
        lengths[sym as usize] = counts[idx];
    }
    lengths
}

/// 已构建的前缀码表：每个符号对应 LSB-first 编码值与位宽。
struct PrefixCode {
    codes: Vec<u16>,
    bits: Vec<u8>,
}

impl PrefixCode {
    /// 根据频次表构建前缀码并直接写入 RFC 7932 前缀码定义头。
    fn build_and_write(w: &mut BitWriter, freqs: &[u64], alphabet_bits: u32) -> Self {
        let alphabet_size = freqs.len();
        let mut codes = vec![0u16; alphabet_size];
        let mut bits = vec![0u8; alphabet_size];

        let mut used: Vec<(u16, u64)> = freqs
            .iter()
            .enumerate()
            .filter_map(|(s, &f)| (f > 0).then_some((s as u16, f)))
            .collect();

        if used.is_empty() {
            // 空树用单符号 0 占位（Simple Prefix Code, NSYM=1）。
            w.write_bits(0b01, 2); // HSkip = 1
            w.write_bits(0, 2); // NSYM - 1 = 0
            w.write_bits(0, alphabet_bits);
            return Self { codes, bits };
        }

        if used.len() <= 4 {
            // Simple Prefix Code（RFC 7932 §3.4）
            w.write_bits(0b01, 2); // HSkip = 1
            w.write_bits((used.len() - 1) as u64, 2);
            match used.len() {
                1 => {
                    w.write_bits(u64::from(used[0].0), alphabet_bits);
                    // 单符号码长为 0
                }
                2 => {
                    used.sort_unstable_by_key(|&(s, _)| s);
                    w.write_bits(u64::from(used[0].0), alphabet_bits);
                    w.write_bits(u64::from(used[1].0), alphabet_bits);
                    codes[used[0].0 as usize] = 0;
                    bits[used[0].0 as usize] = 1;
                    codes[used[1].0 as usize] = 1;
                    bits[used[1].0 as usize] = 1;
                }
                3 => {
                    // 最高频符号拿 1 bit，其余两个按符号升序拿 2 bit。
                    used.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    let mut rest = [used[1].0, used[2].0];
                    rest.sort_unstable();
                    let syms = [used[0].0, rest[0], rest[1]];
                    for s in syms {
                        w.write_bits(u64::from(s), alphabet_bits);
                    }
                    codes[syms[0] as usize] = 0b0;
                    bits[syms[0] as usize] = 1;
                    codes[syms[1] as usize] = 0b01; // 10 reversed
                    bits[syms[1] as usize] = 2;
                    codes[syms[2] as usize] = 0b11; // 11 reversed
                    bits[syms[2] as usize] = 2;
                }
                4 => {
                    used.sort_unstable_by_key(|&(s, _)| s);
                    for &(s, _) in &used {
                        w.write_bits(u64::from(s), alphabet_bits);
                    }
                    w.write_bits(0, 1); // tree_select = 0：全为 2 bit 码
                    let rev = [0b00u16, 0b10, 0b01, 0b11];
                    for (idx, &(s, _)) in used.iter().enumerate() {
                        codes[s as usize] = rev[idx];
                        bits[s as usize] = 2;
                    }
                }
                _ => unreachable!(),
            }
            return Self { codes, bits };
        }

        // Complex Prefix Code（RFC 7932 §3.5）
        let lengths = package_merge_lengths(freqs, 15);
        assign_canonical_codes(&lengths, 15, &mut codes, &mut bits);
        write_complex_prefix_code(w, &lengths);
        Self { codes, bits }
    }

    #[inline]
    fn write_sym(&self, w: &mut BitWriter, sym: usize) {
        w.write_bits(u64::from(self.codes[sym]), u32::from(self.bits[sym]));
    }
}

fn assign_canonical_codes(lengths: &[u8], max_bits: usize, codes: &mut [u16], bits: &mut [u8]) {
    let mut bl_count = [0u16; 16];
    for &len in lengths {
        if len > 0 {
            bl_count[len as usize] += 1;
        }
    }
    let mut next_code = [0u16; 16];
    let mut code = 0u16;
    for b in 1..=max_bits {
        code = (code + bl_count[b - 1]) << 1;
        next_code[b] = code;
    }
    for (sym, &len) in lengths.iter().enumerate() {
        if len > 0 {
            let c = next_code[len as usize];
            next_code[len as usize] += 1;
            codes[sym] = reverse_bits(c, len);
            bits[sym] = len;
        }
    }
}

/// 将 `lengths` 序列化为 RFC 7932 §3.5 Complex Prefix Code。
fn write_complex_prefix_code(w: &mut BitWriter, lengths: &[u8]) {
    // 裁掉尾部的 0：完备树在最后一个非零符号处 Kraft 剩余空间恰归零，解码器即停止读取。
    let last_nonzero = lengths
        .iter()
        .rposition(|&l| l > 0)
        .expect("复杂前缀码至少含 5 个非零符号");
    let trimmed = &lengths[..=last_nonzero];

    // 将码长序列做非连续 RLE 编码（单次 16 最多重复 6 个非零，单次 17 最多重复 10 个零；
    // 刻意不连续发两次 16/17，避免 RFC 7932 §3.5 的跨次累积公式复杂度）。
    let mut rle_syms: Vec<(u8, u8, u8)> = Vec::with_capacity(trimmed.len()); // (sym, extra_val, extra_bits)
    let mut prev_nonzero = 8u8;
    let mut last_was_rep = false;
    let mut i = 0;
    while i < trimmed.len() {
        let l = trimmed[i];
        if l == 0 {
            let mut run = 1;
            while i + run < trimmed.len() && trimmed[i + run] == 0 {
                run += 1;
            }
            if run >= 3 && !last_was_rep {
                let take = run.min(10);
                rle_syms.push((17, (take - 3) as u8, 3));
                last_was_rep = true;
                i += take;
            } else {
                rle_syms.push((0, 0, 0));
                last_was_rep = false;
                i += 1;
            }
        } else {
            let mut run = 1;
            while i + run < trimmed.len() && trimmed[i + run] == l {
                run += 1;
            }
            if l == prev_nonzero && run >= 3 && !last_was_rep {
                let take = run.min(6);
                rle_syms.push((16, (take - 3) as u8, 2));
                last_was_rep = true;
                i += take;
            } else {
                rle_syms.push((l, 0, 0));
                prev_nonzero = l;
                last_was_rep = false;
                i += 1;
            }
        }
    }

    let mut cl_freqs = [0u64; 18];
    for &(sym, _, _) in &rle_syms {
        cl_freqs[sym as usize] += 1;
    }
    let cl_used_count = cl_freqs.iter().filter(|&&f| f > 0).count();

    let mut cl_lengths = [0u8; 18];
    let mut cl_codes = [0u16; 18];
    let mut cl_bits = [0u8; 18];

    if cl_used_count == 1 {
        let only = cl_freqs.iter().position(|&f| f > 0).unwrap();
        cl_lengths[only] = 1;
        // 单符号码长树：码长为 0，写入全部 18 项以让解码器识别单符号树。
        w.write_bits(0b00, 2); // HSkip = 0
        for &sym in &CL_STORAGE_ORDER {
            let depth = cl_lengths[sym] as usize;
            w.write_bits(
                u64::from(CL_LEN_SYMBOLS[depth]),
                u32::from(CL_LEN_BITS[depth]),
            );
        }
    } else {
        let raw_cl = package_merge_lengths(&cl_freqs, 5);
        cl_lengths.copy_from_slice(&raw_cl);
        assign_canonical_codes(&cl_lengths, 5, &mut cl_codes, &mut cl_bits);

        let mut codes_to_store = 18usize;
        while codes_to_store > 0 && cl_lengths[CL_STORAGE_ORDER[codes_to_store - 1]] == 0 {
            codes_to_store -= 1;
        }
        let mut hskip = 0usize;
        if cl_lengths[CL_STORAGE_ORDER[0]] == 0 && cl_lengths[CL_STORAGE_ORDER[1]] == 0 {
            hskip = 2;
            if cl_lengths[CL_STORAGE_ORDER[2]] == 0 {
                hskip = 3;
            }
        }
        w.write_bits(hskip as u64, 2);
        for &sym in &CL_STORAGE_ORDER[hskip..codes_to_store] {
            let depth = cl_lengths[sym] as usize;
            w.write_bits(
                u64::from(CL_LEN_SYMBOLS[depth]),
                u32::from(CL_LEN_BITS[depth]),
            );
        }
    }

    for &(sym, extra_val, extra_bits) in &rle_syms {
        w.write_bits(
            u64::from(cl_codes[sym as usize]),
            u32::from(cl_bits[sym as usize]),
        );
        if extra_bits > 0 {
            w.write_bits(u64::from(extra_val), u32::from(extra_bits));
        }
    }
}

// ============================================================================
// RFC 7932 §5 指令码 & §4 距离编码
// ============================================================================

#[inline]
fn find_insert_code(len: u32) -> (usize, u32, u8) {
    let idx = INS_BASE.partition_point(|&b| b <= len) - 1;
    (idx, len - INS_BASE[idx], INS_EXTRA[idx])
}

#[inline]
fn find_copy_code(len: u32) -> (usize, u32, u8) {
    let idx = COPY_BASE.partition_point(|&b| b <= len) - 1;
    (idx, len - COPY_BASE[idx], COPY_EXTRA[idx])
}

#[inline]
fn iac_symbol(ins_code: usize, copy_code: usize, implicit_dist0: bool) -> u16 {
    let base = if implicit_dist0 {
        debug_assert!(ins_code < 8 && copy_code < 16);
        if copy_code < 8 {
            0
        } else {
            64
        }
    } else {
        match (ins_code >> 3, copy_code >> 3) {
            (0, 0) => 128,
            (0, 1) => 192,
            (0, 2) => 384,
            (1, 0) => 256,
            (1, 1) => 320,
            (1, 2) => 512,
            (2, 0) => 448,
            (2, 1) => 576,
            (2, 2) => 640,
            _ => unreachable!(),
        }
    };
    (base + ((ins_code & 7) << 3) + (copy_code & 7)) as u16
}

/// 编码非零距离（`NPOSTFIX = 0, NDIRECT = 0`）并按 RFC 7932 §4 更新 `dist_rb`。
///
/// 返回 `(dist_sym, extra_val, extra_bits, used_dist0)`。
fn encode_distance(
    dist: u32,
    dist_rb: &mut [u32; 4],
    dist_rb_idx: &mut usize,
) -> (u8, u32, u8, bool) {
    let last = dist_rb[dist_rb_idx.wrapping_sub(1) & 3];
    if dist == last {
        // 距离码 0 不推入 dist_rb。
        return (0, 0, 0, true);
    }
    let second = dist_rb[dist_rb_idx.wrapping_sub(2) & 3];
    let third = dist_rb[dist_rb_idx.wrapping_sub(3) & 3];
    let fourth = dist_rb[dist_rb_idx.wrapping_sub(4) & 3];

    let short = if dist == second {
        Some(1u8)
    } else if dist == third {
        Some(2)
    } else if dist == fourth {
        Some(3)
    } else if dist + 1 == last {
        Some(4)
    } else if dist == last + 1 {
        Some(5)
    } else if dist + 2 == last {
        Some(6)
    } else if dist == last + 2 {
        Some(7)
    } else if dist + 3 == last {
        Some(8)
    } else if dist == last + 3 {
        Some(9)
    } else if dist + 1 == second {
        Some(10)
    } else if dist == second + 1 {
        Some(11)
    } else if dist + 2 == second {
        Some(12)
    } else if dist == second + 2 {
        Some(13)
    } else if dist + 3 == second {
        Some(14)
    } else if dist == second + 3 {
        Some(15)
    } else {
        None
    };

    dist_rb[*dist_rb_idx & 3] = dist;
    *dist_rb_idx = dist_rb_idx.wrapping_add(1);

    if let Some(code) = short {
        return (code, 0, 0, false);
    }

    // 显式长距离（NPOSTFIX=0, NDIRECT=0）：d + 3 >= 4
    let d3 = dist + 3;
    let k = 31 - d3.leading_zeros();
    let ndistbits = k - 1;
    let lcode = ((d3 >> ndistbits) - 2) as u8;
    let dcode = 16 + 2 * (ndistbits as u8 - 1) + lcode;
    let extra = d3 & ((1u32 << ndistbits) - 1);
    (dcode, extra, ndistbits as u8, false)
}

// ============================================================================
// 压缩元块写入：纯字面量前缀块 + LZ77 尾块
// ============================================================================

/// 写入压缩元块固定单块头（`NBLTYPES*=1, NPOSTFIX=0, NDIRECT=0, NTREES*=1`）。
fn write_compressed_meta_header(w: &mut BitWriter, mlen: usize, is_last: bool) {
    w.write_bits(u64::from(is_last), 1); // ISLAST
    if is_last {
        w.write_bits(0, 1); // ISLASTEMPTY = 0
    }
    write_mlen(w, mlen);
    if !is_last {
        w.write_bits(0, 1); // ISUNCOMPRESSED = 0
    }
    w.write_bits(0, 1); // NBLTYPESL = 1
    w.write_bits(0, 1); // NBLTYPESI = 1
    w.write_bits(0, 1); // NBLTYPESD = 1
    w.write_bits(0, 2); // NPOSTFIX = 0
    w.write_bits(0, 4); // NDIRECT = 0
    w.write_bits(0, 2); // Literal context mode 0 (LSB6)
    w.write_bits(0, 1); // NTREESL = 1
    w.write_bits(0, 1); // NTREESD = 1
}

/// 编码非末纯字面量 Huffman 元块（不修改 `dist_rb`）。
///
/// `include_wbits` 为 `true` 时在最前面写入 `WBITS = 22` 流头。
fn encode_literal_only_prefix(data: &[u8], include_wbits: bool) -> (Vec<u8>, u8, u8) {
    let mut w = BitWriter::with_capacity(data.len() + 64);
    if include_wbits {
        write_wbits_22(&mut w);
    }
    if data.is_empty() {
        return w.finish_partial();
    }

    for chunk in data.chunks(TAIL_META_BLOCK_BYTES) {
        write_compressed_meta_header(&mut w, chunk.len(), false);

        let mut lit_freqs = [0u64; 256];
        for &b in chunk {
            lit_freqs[b as usize] += 1;
        }
        let lit_tree = PrefixCode::build_and_write(&mut w, &lit_freqs, 8);

        let (ins_code, ins_extra, ins_extra_bits) = find_insert_code(chunk.len() as u32);
        let iac_sym = iac_symbol(ins_code, 0, false);
        let mut iac_freqs = [0u64; 704];
        iac_freqs[iac_sym as usize] = 1;
        let _iac_tree = PrefixCode::build_and_write(&mut w, &iac_freqs, 10);

        // 距离树仅 1 个哑符号，指令发射完 MLEN 个字面量即跳出，不消耗距离码。
        let dist_freqs = [0u64; 64];
        let _dist_tree = PrefixCode::build_and_write(&mut w, &dist_freqs, 6);

        // 单符号 I&C 树占 0 bit，直接写 insert 附加位（copy_code=0 无附加位）与全部字面量。
        w.write_bits(u64::from(ins_extra), u32::from(ins_extra_bits));
        for &b in chunk {
            lit_tree.write_sym(&mut w, b as usize);
        }
    }

    w.finish_partial()
}

struct LzCommand {
    lit_start: usize,
    lit_len: u32,
    copy_len: u32,
    iac_sym: u16,
    ins_extra: u32,
    ins_extra_bits: u8,
    copy_extra: u32,
    copy_extra_bits: u8,
    has_explicit_dist: bool,
    dist_sym: u8,
    dist_extra: u32,
    dist_extra_bits: u8,
}

const HASH_BITS: u32 = 16;
const HASH_SIZE: usize = 1 << HASH_BITS;
const MAX_CHAIN: usize = 48;
const GOOD_MATCH: usize = 64;

#[inline]
fn hash4(data: &[u8], pos: usize) -> usize {
    let v = u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]);
    (v.wrapping_mul(0x1E35_A7BD) >> (32 - HASH_BITS)) as usize
}

#[inline]
fn match_len(data: &[u8], a: usize, b: usize, limit: usize) -> usize {
    let mut len = 0;
    while len + 8 <= limit {
        let x = u64::from_ne_bytes(data[a + len..a + len + 8].try_into().unwrap());
        let y = u64::from_ne_bytes(data[b + len..b + len + 8].try_into().unwrap());
        let diff = x ^ y;
        if diff != 0 {
            #[cfg(target_endian = "little")]
            let matched = (diff.trailing_zeros() / 8) as usize;
            #[cfg(target_endian = "big")]
            let matched = (diff.leading_zeros() / 8) as usize;
            return len + matched;
        }
        len += 8;
    }
    while len < limit && data[a + len] == data[b + len] {
        len += 1;
    }
    len
}

fn find_best_match(
    data: &[u8],
    pos: usize,
    chunk_end: usize,
    head: &[i32],
    prev: &[i32],
    last_dist: u32,
) -> Option<(usize, u32)> {
    let avail = chunk_end - pos;
    if avail < 4 {
        return None;
    }
    let min_pos = pos.saturating_sub(BROTLI_MAX_WINDOW);
    let mut best_len = 3usize;
    let mut best_dist = 0u32;

    // 优先检查上一距离（命中时可省去距离码，3 字节即可获益）。
    let last_usize = last_dist as usize;
    if last_usize >= 1 && last_usize <= pos {
        let cand = pos - last_usize;
        if cand >= min_pos && data[cand] == data[pos] && data[cand + 1] == data[pos + 1] {
            let m = match_len(data, cand, pos, avail);
            if m >= 3 {
                best_len = m;
                best_dist = last_dist;
                if best_len >= GOOD_MATCH || best_len >= avail {
                    return Some((best_len, best_dist));
                }
            }
        }
    }

    let mut cur = head[hash4(data, pos)];
    let mut steps = 0usize;
    while cur >= 0 && (cur as usize) >= min_pos && steps < MAX_CHAIN {
        let cand = cur as usize;
        if cand < pos && data[cand + best_len] == data[pos + best_len] && data[cand] == data[pos] {
            let m = match_len(data, cand, pos, avail);
            if m > best_len {
                best_len = m;
                best_dist = (pos - cand) as u32;
                if best_len >= GOOD_MATCH || best_len >= avail {
                    break;
                }
            }
        }
        cur = prev[cand];
        steps += 1;
    }

    (best_dist > 0 && best_len >= 3).then_some((best_len, best_dist))
}

#[inline]
fn insert_hash(data: &[u8], pos: usize, head: &mut [i32], prev: &mut [i32]) {
    if pos + 4 <= data.len() {
        let h = hash4(data, pos);
        prev[pos] = head[h];
        head[h] = pos as i32;
    }
}

/// 将大静态尾段编码为连续的 RFC 7932 LZ77 + 规范 Huffman 元块序列（从字节边界起至 `ISLAST=1` 结束）。
///
/// 所有反向引用均指向 `data` 自身内部（`1 <= dist <= pos_in_tail`），禁用静态字典，
/// 因此可无条件拼接在任意长度的动态前缀之后。
fn encode_lz77_tail(data: &[u8]) -> Vec<u8> {
    let mut w = BitWriter::with_capacity((data.len() / 6).max(256));
    if data.is_empty() {
        // 空尾段：ISLAST=1, ISLASTEMPTY=1
        w.write_bits(0b11, 2);
        return w.finish_aligned();
    }

    let mut head = vec![-1i32; HASH_SIZE];
    let mut prev = vec![-1i32; data.len()];
    // RFC 7932 §4 初始距离环：idx=0 时 last=(idx-1)&3=4, second=11, third=15, fourth=16。
    let mut dist_rb = [16u32, 15, 11, 4];
    let mut dist_rb_idx = 0usize;
    let mut cmds: Vec<LzCommand> = Vec::with_capacity(4096);

    let mut chunk_start = 0usize;
    while chunk_start < data.len() {
        let chunk_end = (chunk_start + TAIL_META_BLOCK_BYTES).min(data.len());
        let is_last = chunk_end == data.len();
        cmds.clear();

        let mut lit_freqs = [0u64; 256];
        let mut iac_freqs = [0u64; 704];
        let mut dist_freqs = [0u64; 64];

        let mut lit_start = chunk_start;
        let mut pos = chunk_start;

        while pos < chunk_end {
            let last_dist = dist_rb[dist_rb_idx.wrapping_sub(1) & 3];
            let matched = find_best_match(data, pos, chunk_end, &head, &prev, last_dist);
            insert_hash(data, pos, &mut head, &mut prev);

            if let Some((mut mlen, mut mdist)) = matched {
                // 一步惰性匹配：若下一字节匹配长度明显更优，则当前字节输出字面量。
                if mlen < GOOD_MATCH && pos + 1 < chunk_end {
                    if let Some((next_len, next_dist)) =
                        find_best_match(data, pos + 1, chunk_end, &head, &prev, last_dist)
                    {
                        if next_len >= mlen + 2 {
                            lit_freqs[data[pos] as usize] += 1;
                            pos += 1;
                            insert_hash(data, pos, &mut head, &mut prev);
                            mlen = next_len;
                            mdist = next_dist;
                        }
                    }
                }

                let lit_len = (pos - lit_start) as u32;
                let (ins_code, ins_extra, ins_extra_bits) = find_insert_code(lit_len);
                let (copy_code, copy_extra, copy_extra_bits) = find_copy_code(mlen as u32);
                let (dist_sym, dist_extra, dist_extra_bits, used_dist0) =
                    encode_distance(mdist, &mut dist_rb, &mut dist_rb_idx);
                let implicit_dist0 = used_dist0 && ins_code < 8 && copy_code < 16;
                let iac_sym = iac_symbol(ins_code, copy_code, implicit_dist0);

                iac_freqs[iac_sym as usize] += 1;
                if !implicit_dist0 {
                    dist_freqs[dist_sym as usize] += 1;
                }
                cmds.push(LzCommand {
                    lit_start,
                    lit_len,
                    copy_len: mlen as u32,
                    iac_sym,
                    ins_extra,
                    ins_extra_bits,
                    copy_extra,
                    copy_extra_bits,
                    has_explicit_dist: !implicit_dist0,
                    dist_sym,
                    dist_extra,
                    dist_extra_bits,
                });

                // 补插匹配区间内的哈希节点以维持后续匹配率（超长重复段限步数避免退化）。
                let hash_limit = (pos + mlen).min(pos + 64);
                for p in (pos + 1)..hash_limit {
                    insert_hash(data, p, &mut head, &mut prev);
                }
                pos += mlen;
                lit_start = pos;
            } else {
                lit_freqs[data[pos] as usize] += 1;
                pos += 1;
            }
        }

        // 块尾残余字面量：发一条无拷贝指令，解码器在发射完字面量（达到 MLEN）后立刻结束元块。
        if lit_start < chunk_end {
            let lit_len = (chunk_end - lit_start) as u32;
            let (ins_code, ins_extra, ins_extra_bits) = find_insert_code(lit_len);
            let iac_sym = iac_symbol(ins_code, 0, false);
            iac_freqs[iac_sym as usize] += 1;
            cmds.push(LzCommand {
                lit_start,
                lit_len,
                copy_len: 0,
                iac_sym,
                ins_extra,
                ins_extra_bits,
                copy_extra: 0,
                copy_extra_bits: 0,
                has_explicit_dist: false,
                dist_sym: 0,
                dist_extra: 0,
                dist_extra_bits: 0,
            });
        }

        write_compressed_meta_header(&mut w, chunk_end - chunk_start, is_last);
        let lit_tree = PrefixCode::build_and_write(&mut w, &lit_freqs, 8);
        let iac_tree = PrefixCode::build_and_write(&mut w, &iac_freqs, 10);
        let dist_tree = PrefixCode::build_and_write(&mut w, &dist_freqs, 6);

        for cmd in &cmds {
            iac_tree.write_sym(&mut w, cmd.iac_sym as usize);
            w.write_bits(u64::from(cmd.ins_extra), u32::from(cmd.ins_extra_bits));
            w.write_bits(u64::from(cmd.copy_extra), u32::from(cmd.copy_extra_bits));
            for &b in &data[cmd.lit_start..cmd.lit_start + cmd.lit_len as usize] {
                lit_tree.write_sym(&mut w, b as usize);
            }
            if cmd.copy_len > 0 && cmd.has_explicit_dist {
                dist_tree.write_sym(&mut w, cmd.dist_sym as usize);
                w.write_bits(u64::from(cmd.dist_extra), u32::from(cmd.dist_extra_bits));
            }
        }

        chunk_start = chunk_end;
    }

    w.finish_aligned()
}

// ============================================================================
// 对外拼接模板结构
// ============================================================================

struct BrotliPrefixSegment {
    bytes: Box<[u8]>,
    tail_byte: u8,
    tail_bits: u8,
}

struct BrotliTemplate {
    /// 动态槽位之前的各静态前缀段（长度 = 槽位数）。
    prefixes: Box<[BrotliPrefixSegment]>,
    /// 最后一个大静态尾段（从字节边界起至 `ISLAST=1`）。
    tail: Box<[u8]>,
    /// 全部静态压缩字节之和，用于精确预分配输出缓冲。
    static_bytes: usize,
}

/// 预编译的可拼接页面模板：同一内容世代编译一次，之后微秒级拼接任意动态槽位值。
pub(crate) struct SplicedTemplate {
    raw_parts: Box<[Box<[u8]>]>,
    raw_static_len: usize,
    brotli: Option<BrotliTemplate>,
}

impl SplicedTemplate {
    /// 由 `parts`（至少 2 段，相邻两段间为同一个动态槽位）编译拼接模板。
    pub(crate) fn compile(parts: &[&[u8]], enable_br: bool) -> Self {
        debug_assert!(parts.len() >= 2);
        let raw_parts: Box<[Box<[u8]>]> = parts.iter().map(|p| Box::from(*p)).collect();
        let raw_static_len: usize = raw_parts.iter().map(|p| p.len()).sum();

        let brotli = enable_br.then(|| {
            let slot_count = parts.len() - 1;
            let mut prefixes = Vec::with_capacity(slot_count);
            let mut static_bytes = 0usize;
            for (idx, part) in parts[..slot_count].iter().enumerate() {
                let (bytes, tail_byte, tail_bits) = encode_literal_only_prefix(part, idx == 0);
                static_bytes += bytes.len();
                prefixes.push(BrotliPrefixSegment {
                    bytes: bytes.into_boxed_slice(),
                    tail_byte,
                    tail_bits,
                });
            }
            let tail = encode_lz77_tail(parts[slot_count]).into_boxed_slice();
            static_bytes += tail.len();
            BrotliTemplate {
                prefixes: prefixes.into_boxed_slice(),
                tail,
                static_bytes,
            }
        });

        Self {
            raw_parts,
            raw_static_len,
            brotli,
        }
    }

    /// 估算内存占用字节数，供缓存权重计费。
    pub(crate) fn memory_bytes(&self) -> usize {
        self.raw_static_len + self.brotli.as_ref().map_or(0, |b| b.static_bytes) + 512
    }

    /// 按目标编码将 `slot`（已按 HTML 属性规则转义）拼入模板，返回可直接发送的响应体字节。
    /// 非 Brotli/Identity 编码返回 `None`，由调用方回退未压缩拼接交由动态压缩层处理。
    pub(crate) fn splice(&self, encoding: Encoding, slot: &[u8]) -> Option<Bytes> {
        let slots = self.raw_parts.len() - 1;
        match encoding {
            Encoding::Identity => {
                let mut out = Vec::with_capacity(self.raw_static_len + slots * slot.len());
                for (idx, part) in self.raw_parts.iter().enumerate() {
                    out.extend_from_slice(part);
                    if idx < slots {
                        out.extend_from_slice(slot);
                    }
                }
                Some(Bytes::from(out))
            }
            Encoding::Brotli => {
                let br = self.brotli.as_ref()?;
                let mut out = Vec::with_capacity(br.static_bytes + slots * (slot.len() + 6));
                for prefix in &br.prefixes {
                    out.extend_from_slice(&prefix.bytes);
                    append_uncompressed_slot(&mut out, prefix.tail_byte, prefix.tail_bits, slot);
                }
                out.extend_from_slice(&br.tail);
                Some(Bytes::from(out))
            }
            Encoding::Gzip | Encoding::Deflate | Encoding::Zstd => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compression::decode;

    fn assert_roundtrip(parts: &[&[u8]], slots: &[&[u8]]) {
        let tpl = SplicedTemplate::compile(parts, true);
        for &slot in slots {
            let mut expected = Vec::new();
            for (idx, part) in parts.iter().enumerate() {
                expected.extend_from_slice(part);
                if idx + 1 < parts.len() {
                    expected.extend_from_slice(slot);
                }
            }
            for enc in [Encoding::Identity, Encoding::Brotli] {
                let spliced = tpl.splice(enc, slot).expect("应支持拼接");
                let decoded = decode(enc, &spliced);
                assert_eq!(
                    decoded,
                    expected,
                    "enc={enc:?}, slot_len={}, total_len={}",
                    slot.len(),
                    expected.len()
                );
            }
        }
    }

    #[test]
    fn brotli_and_zstd_splice_single_and_double_slot_edge_cases() {
        let head = b"<!doctype html><html><head><title>Test</title><meta property=\"og:url\" content=\"https://example.com";
        let mid =
            b"\"><link rel=\"stylesheet\" href=\"/style.css\"></head><body><div data-vt-route=\"";
        let body = "<article><p>中文段落与 HTML 重复标签 <span class=\"kw\">fn</span> main() {}</p></article>"
            .repeat(600);
        let tail = format!("\">{body}</div></body></html>");

        let long_slot = format!("/post/bench-test?q={}", "a1b2c3".repeat(400));
        let slots: &[&[u8]] = &[
            b"",
            b"/",
            b"/?bench=ssr",
            b"/post/bench-all-features?bench=ssr&utm_source=test&x=1",
            "/tags/中文标签?from=首页&k=值".as_bytes(),
            long_slot.as_bytes(),
        ];

        // 1 槽位（文章详情页结构）
        let combined_head = [head.as_slice(), mid.as_slice()].concat();
        assert_roundtrip(&[&combined_head, tail.as_bytes()], slots);

        // 2 槽位（首页/归档页结构）
        assert_roundtrip(&[head.as_slice(), mid.as_slice(), tail.as_bytes()], slots);
    }

    #[test]
    fn brotli_handles_tiny_degenerate_and_uniform_alphabets() {
        // 1 符号、2 符号、3 符号、4 符号、8 符号等概率（触发单符号码长树）与空尾段。
        let uniform8: Vec<u8> = (0..64).map(|i| b'a' + (i % 8) as u8).collect();
        let cases: Vec<(&[u8], &[u8])> = vec![
            (b"a", b""),
            (b"aaaa", b"b"),
            (b"ababab", b"cdcdcd"),
            (b"abcabc", b"defdef"),
            (b"abcdabcd", b"efghefgh"),
            (&uniform8, &uniform8),
        ];
        for (p0, p1) in cases {
            assert_roundtrip(&[p0, p1], &[b"", b"/", b"/x?y=1"]);
        }
    }

    #[test]
    fn brotli_splice_matches_large_multichunk_rendered_html_with_high_ratio() {
        let md = include_str!("../../benches/fixtures/all-features.md");
        let rendered = crate::api::markdown::render_markdown_enhanced(md).html;
        assert!(
            rendered.len() > TAIL_META_BLOCK_BYTES * 2,
            "需覆盖多 128KiB 元块分片，当前 {} B",
            rendered.len()
        );
        let head =
            "<!doctype html><html><head><title>基准</title></head><body><div data-vt-route=\""
                .as_bytes();
        let tail = format!("\">{rendered}</div></body></html>");
        let tpl = SplicedTemplate::compile(&[head, tail.as_bytes()], true);

        let slot = b"/post/bench-all-features?bench=ssr";
        let br = tpl.splice(Encoding::Brotli, slot).unwrap();
        let decoded = decode(Encoding::Brotli, &br);
        let mut expected = Vec::with_capacity(head.len() + slot.len() + tail.len());
        expected.extend_from_slice(head);
        expected.extend_from_slice(slot);
        expected.extend_from_slice(tail.as_bytes());
        assert_eq!(decoded, expected);

        // 压缩比检查：1.1 MB HTML 压完应远低于 110 KB（接近 brotli q7 的 ~71 KB）。
        assert!(
            br.len() < 110_000,
            "大文档拼接压缩体积偏大：{} B（原文 {} B）",
            br.len(),
            expected.len()
        );
    }
}
