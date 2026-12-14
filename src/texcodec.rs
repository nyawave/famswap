use anyhow::{Result, bail};
use image::RgbaImage;

pub fn bytes_per_block(pf: &str) -> Option<(u32, usize)> {
    Some(match pf {
        "PF_DXT1" | "PF_BC4" => (4, 8),
        "PF_DXT5" | "PF_BC5" | "PF_BC7" | "PF_DXT3" => (4, 16),
        "PF_B8G8R8A8" | "PF_R8G8B8A8" => (1, 4),
        "PF_G8" => (1, 1),
        _ => return None,
    })
}

pub fn expected_size(pf: &str, w: u32, h: u32) -> Option<usize> {
    let (b, n) = bytes_per_block(pf)?;
    Some((w.div_ceil(b) * h.div_ceil(b)) as usize * n)
}

pub fn is_supported(pf: &str) -> bool {
    bytes_per_block(pf).is_some()
}

pub fn decode(pf: &str, data: &[u8], w: u32, h: u32) -> Result<RgbaImage> {
    let (wu, hu) = (w as usize, h as usize);
    let mut out = RgbaImage::new(w, h);
    match pf {
        "PF_B8G8R8A8" | "PF_R8G8B8A8" | "PF_G8" => {
            for (i, px) in out.pixels_mut().enumerate() {
                px.0 = match pf {
                    "PF_B8G8R8A8" => [
                        data[i * 4 + 2],
                        data[i * 4 + 1],
                        data[i * 4],
                        data[i * 4 + 3],
                    ],
                    "PF_R8G8B8A8" => [
                        data[i * 4],
                        data[i * 4 + 1],
                        data[i * 4 + 2],
                        data[i * 4 + 3],
                    ],
                    _ => [data[i], data[i], data[i], 255],
                };
            }
            return Ok(out);
        }
        _ => {}
    }
    let pw = w.div_ceil(4) as usize * 4;
    let ph = h.div_ceil(4) as usize * 4;
    let mut buf = vec![0u32; pw * ph];
    let r = match pf {
        "PF_DXT1" => texture2ddecoder::decode_bc1(data, pw, ph, &mut buf),
        "PF_DXT3" => texture2ddecoder::decode_bc2(data, pw, ph, &mut buf),
        "PF_DXT5" => texture2ddecoder::decode_bc3(data, pw, ph, &mut buf),
        "PF_BC4" => texture2ddecoder::decode_bc4(data, pw, ph, &mut buf),
        "PF_BC5" => texture2ddecoder::decode_bc5(data, pw, ph, &mut buf),
        "PF_BC7" => texture2ddecoder::decode_bc7(data, pw, ph, &mut buf),
        _ => bail!("unsupported pixel format {pf}"),
    };
    r.map_err(|e| anyhow::anyhow!("decode {pf}: {e}"))?;
    for y in 0..hu {
        for x in 0..wu {
            let [b, g, r, a] = buf[y * pw + x].to_le_bytes();
            out.put_pixel(x as u32, y as u32, image::Rgba([r, g, b, a]));
        }
    }
    Ok(out)
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum, serde::Serialize, serde::Deserialize,
)]
pub enum Quality {
    Fast,
    Normal,
    Best,
}

pub fn encode(pf: &str, img: &RgbaImage, quality: Quality) -> Result<Vec<u8>> {
    let (w, h) = img.dimensions();
    match pf {
        "PF_B8G8R8A8" => {
            return Ok(img
                .pixels()
                .flat_map(|p| [p.0[2], p.0[1], p.0[0], p.0[3]])
                .collect());
        }
        "PF_R8G8B8A8" => return Ok(img.as_raw().clone()),
        "PF_G8" => return Ok(img.pixels().map(|p| p.0[0]).collect()),
        _ => {}
    }
    let pw = w.div_ceil(4) * 4;
    let ph = h.div_ceil(4) * 4;
    let padded: RgbaImage = if pw != w || ph != h {
        RgbaImage::from_fn(pw, ph, |x, y| *img.get_pixel(x.min(w - 1), y.min(h - 1)))
    } else {
        img.clone()
    };
    let surf = intel_tex_2::RgbaSurface {
        data: padded.as_raw(),
        width: pw,
        height: ph,
        stride: pw * 4,
    };
    Ok(match pf {
        "PF_BC7" => {
            let has_alpha = img.pixels().any(|p| p.0[3] != 255);
            let s = match (quality, has_alpha) {
                (Quality::Fast, true) => intel_tex_2::bc7::alpha_very_fast_settings(),
                (Quality::Normal, true) => intel_tex_2::bc7::alpha_fast_settings(),
                (Quality::Best, true) => intel_tex_2::bc7::alpha_basic_settings(),
                (Quality::Fast, false) => intel_tex_2::bc7::opaque_very_fast_settings(),
                (Quality::Normal, false) => intel_tex_2::bc7::opaque_fast_settings(),
                (Quality::Best, false) => intel_tex_2::bc7::opaque_basic_settings(),
            };
            encode_parallel(&padded, 16, |s2| intel_tex_2::bc7::compress_blocks(&s, s2))
        }
        "PF_DXT1" => encode_parallel(&padded, 8, intel_tex_2::bc1::compress_blocks),
        "PF_DXT5" => encode_parallel(&padded, 16, intel_tex_2::bc3::compress_blocks),
        "PF_BC4" => {
            let r: Vec<u8> = padded.pixels().map(|p| p.0[0]).collect();
            intel_tex_2::bc4::compress_blocks(&intel_tex_2::RSurface {
                data: &r,
                width: pw,
                height: ph,
                stride: pw,
            })
        }
        "PF_BC5" => {
            let rg: Vec<u8> = padded.pixels().flat_map(|p| [p.0[0], p.0[1]]).collect();
            intel_tex_2::bc5::compress_blocks(&intel_tex_2::RgSurface {
                data: &rg,
                width: pw,
                height: ph,
                stride: pw * 2,
            })
        }
        _ => {
            let _ = surf;
            bail!("unsupported pixel format {pf}")
        }
    })
}

fn encode_parallel<F>(img: &RgbaImage, block_bytes: usize, f: F) -> Vec<u8>
where
    F: Fn(&intel_tex_2::RgbaSurface) -> Vec<u8> + Sync,
{
    let (w, h) = img.dimensions();
    let rows = (h / 4) as usize;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(rows.max(1));
    let per = rows.div_ceil(threads);
    let raw = img.as_raw();
    let stride = (w * 4) as usize;
    let mut parts: Vec<Vec<u8>> = vec![Vec::new(); threads];
    std::thread::scope(|sc| {
        for (t, slot) in parts.iter_mut().enumerate() {
            let r0 = t * per;
            let r1 = ((t + 1) * per).min(rows);
            if r0 >= r1 {
                continue;
            }
            let f = &f;
            sc.spawn(move || {
                let data = &raw[r0 * 4 * stride..r1 * 4 * stride];
                let s = intel_tex_2::RgbaSurface {
                    data,
                    width: w,
                    height: ((r1 - r0) * 4) as u32,
                    stride: w * 4,
                };
                *slot = f(&s);
            });
        }
    });
    let out: Vec<u8> = parts.concat();
    debug_assert_eq!(out.len(), (w as usize / 4) * rows * block_bytes);
    out
}
