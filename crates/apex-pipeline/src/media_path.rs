use std::path::{Path, PathBuf};

pub fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let Some(value) = path.to_str() else {
        return path.to_path_buf();
    };
    if value
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
    {
        return PathBuf::from(format!(r"\\{}", &value[8..]));
    }
    if value
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\"))
    {
        return PathBuf::from(&value[4..]);
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_drive_verbatim_prefix() {
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\G:\Outplayed\a.mp4")),
            PathBuf::from(r"G:\Outplayed\a.mp4")
        );
    }

    #[test]
    fn converts_unc_verbatim_prefix_case_insensitively() {
        for path in [r"\\?\UNC\nas\share\a.mp4", r"\\?\unc\nas\share\a.mp4"] {
            assert_eq!(
                strip_windows_verbatim_prefix(Path::new(path)),
                PathBuf::from(r"\\nas\share\a.mp4")
            );
        }
    }

    #[test]
    fn keeps_normal_paths_unchanged() {
        for path in [
            r"G:\Outplayed\a.mp4",
            r"\\nas\share\a.mp4",
            "/Users/player/Videos/a.mp4",
            r"relative\a.mp4",
        ] {
            assert_eq!(
                strip_windows_verbatim_prefix(Path::new(path)),
                PathBuf::from(path)
            );
        }
    }
}
