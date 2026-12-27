use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path},
};
use tauri::http::{Method, Request, Response};

// Tauri buffers each response. Limit every video read, including open-ended probes.
const CHUNK: u64 = 4 * 1024 * 1024;
fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let last = size.checked_sub(1)?;
    let (a, b) = value.strip_prefix("bytes=")?.split_once('-')?;
    let number = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    if a.is_empty() {
        let count = number(b)?;
        return (count > 0).then_some((size.saturating_sub(count), last));
    }
    let start = number(a)?;
    let end = if b.is_empty() {
        last
    } else {
        number(b)?.min(last)
    };
    (start <= end).then_some((start, end))
}

pub fn serve(req: Request<Vec<u8>>, allowed: impl FnOnce(&Path) -> bool) -> Response<Vec<u8>> {
    let error = |status: u16| Response::builder().status(status).body(vec![]).unwrap();
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return error(405);
    }
    if let Some(key) = req
        .uri()
        .path()
        .strip_prefix("/map/")
        .and_then(|path| path.strip_suffix(".jpg"))
    {
        let Some(jpeg) = apex_pipeline::embedded_map_jpeg(key) else {
            return error(404);
        };
        return Response::builder()
            .header("Content-Type", "image/jpeg")
            .header("Content-Length", jpeg.len())
            .header("Cache-Control", "public, max-age=31536000, immutable")
            .header("X-Content-Type-Options", "nosniff")
            .body(if req.method() == Method::HEAD {
                vec![]
            } else {
                jpeg.to_vec()
            })
            .unwrap();
    }
    let Ok(raw) = percent_encoding::percent_decode_str(req.uri().path().trim_start_matches('/'))
        .decode_utf8()
    else {
        return error(400);
    };
    #[cfg(windows)]
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let path = Path::new(&*raw);
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return error(403);
    }
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        || raw[2..].contains(':')
    {
        return error(403);
    }
    if !allowed(path) {
        return error(403);
    }
    let mime = match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return error(403),
    };
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return error(404);
    }
    let Ok(mut file) = File::open(path) else {
        return error(404);
    };
    let Ok(meta) = file.metadata() else {
        return error(500);
    };
    if !meta.is_file() {
        return error(403);
    }
    let size = meta.len();
    let mut response = Response::builder()
        .header("Accept-Ranges", "bytes")
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff");
    let head = req.method() == Method::HEAD;
    let (start, len) = if !head
        && (req.headers().contains_key("range") || (mime.starts_with("video") && size > CHUNK))
    {
        let value = req
            .headers()
            .get("range")
            .map_or("bytes=0-", |v| v.to_str().unwrap_or_default());
        let Some((start, end)) = range(value, size) else {
            return response
                .status(416)
                .header("Content-Range", format!("bytes */{size}"))
                .body(vec![])
                .unwrap();
        };
        let end = end.min(start.saturating_add(CHUNK - 1));
        response = response
            .status(206)
            .header("Content-Range", format!("bytes {start}-{end}/{size}"));
        (start, end - start + 1)
    } else {
        (0, size)
    };
    let mut body = vec![];
    if !head {
        if len > 64 * 1024 * 1024 {
            return error(413);
        }
        body.resize(len as usize, 0);
        if file
            .seek(SeekFrom::Start(start))
            .and_then(|_| file.read_exact(&mut body))
            .is_err()
        {
            return error(500);
        }
    }
    response.header("Content-Length", len).body(body).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        for (s, want) in [
            ("0-0", (0, 0)),
            ("3-", (3, 9)),
            ("-4", (6, 9)),
            ("-20", (0, 9)),
            ("7-30", (7, 9)),
        ] {
            assert_eq!(range(&format!("bytes={s}"), 10), Some(want))
        }
        for s in ["-0", "10-", "5-4", "1-2,4-6", "+2-", "-"] {
            assert_eq!(range(&format!("bytes={s}"), 10), None)
        }
        assert_eq!(range("bytes=0-", 0), None);
    }
    #[test]
    fn serves_embedded_maps() {
        let res = serve(
            Request::get("apexmedia://localhost/map/worlds_edge.jpg")
                .body(vec![])
                .unwrap(),
            |_| panic!("embedded maps do not use filesystem scope"),
        );
        assert_eq!(res.status(), 200);
        assert_eq!(res.headers()["content-type"], "image/jpeg");
        assert_eq!(
            res.headers()["cache-control"],
            "public, max-age=31536000, immutable"
        );
        assert_eq!(&res.body()[..2], &[0xff, 0xd8]);
        let missing = serve(
            Request::get("apexmedia://localhost/map/unknown.jpg")
                .body(vec![])
                .unwrap(),
            |_| true,
        );
        assert_eq!(missing.status(), 404);
    }

    #[test]
    fn slices() {
        let path = std::env::temp_dir().join(format!("apex test {}.mp4", std::process::id()));
        std::fs::write(&path, b"abcdef").unwrap();
        let uri = format!(
            "apexmedia://localhost/{}",
            percent_encoding::utf8_percent_encode(
                path.to_str().unwrap(),
                percent_encoding::NON_ALPHANUMERIC
            )
        );
        let res = serve(
            Request::get(uri)
                .header("range", "bytes=2-4")
                .body(vec![])
                .unwrap(),
            |p| p == path,
        );
        std::fs::remove_file(path).unwrap();
        assert_eq!(res.status(), 206);
        assert_eq!(res.headers()["content-range"], "bytes 2-4/6");
        assert_eq!(res.body(), b"cde");
    }
}
