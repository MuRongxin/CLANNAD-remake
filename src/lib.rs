pub mod content;
pub mod local_content;
pub mod overlay;
pub mod legacy;
pub mod gamepad;
pub mod legacy_cli;
pub mod profile;
pub mod captions;
pub mod movies;
pub mod credits;
pub mod direction;
pub mod persistence;
pub mod story;
#[cfg(windows)]
pub mod windows_pack;

pub mod assets {
    #[derive(Clone, Copy)]
    pub enum AssetBytes {
        Embedded(&'static [u8]),
        #[cfg(windows)]
        Packed { start: usize, end: usize },
    }

    impl AssetBytes {
        pub fn get(self) -> &'static [u8] {
            match self {
                Self::Embedded(bytes) => bytes,
                #[cfg(windows)]
                Self::Packed { start, end } => &crate::windows_pack::bytes()[start..end],
            }
        }

        #[cfg(windows)]
        pub fn packed_range(self) -> Option<(u64, u64)> {
            match self {
                Self::Packed { start, end } => Some((start as u64, end as u64)),
                Self::Embedded(_) => None,
            }
        }
    }

    /// Single read-only copy shared across audio verification and diagnostics.
    pub static EMBEDDED_AUDIO_PROVENANCE: &str = include_str!("../assets/audio/provenance.json");

    include!(concat!(env!("OUT_DIR"), "/chapter_assets.rs"));

    pub fn art(resource: &str) -> Option<&'static Art> {
        if let Some(content) = crate::content::active() {
            return content.artwork(resource);
        }
        embedded_art(resource)
    }

    pub fn music_bytes(resource: &str) -> Option<&'static [u8]> {
        if let Some(content) = crate::content::active() {
            return content.music(resource);
        }
        embedded_music_bytes(resource)
    }

    pub fn has_music(resource: &str) -> bool {
        crate::content::active().map_or_else(
            || embedded_has_music(resource),
            |book| book.music_key(resource).is_some(),
        )
    }

    #[cfg(test)]
    pub fn standard_path(art: &Art) -> std::path::PathBuf {
        let root = std::path::Path::new("assets/art-q98");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
        let path = art.path.replace('\\', "/");
        let Some(id) = manifest["source_map"][&path].as_str() else {
            return art.path.into();
        };
        let entry = &manifest["results"][id];
        use sha2::{Digest, Sha256};
        let hash = format!("{:x}", Sha256::digest(std::fs::read(art.path).unwrap()));
        if entry["input_sha256"] != hash {
            return art.path.into();
        }
        root.join(entry["path"].as_str().unwrap())
    }

    /// Baked lighting belongs to its setting; the script keeps its original sprite ID.
    pub fn portrait_art(resource: &str, background: &str) -> Option<&'static Art> {
        if crate::content::active().is_some() {
            // These full-frame illustrations already include the foreground.
            return match background {
                "CG04A" | "CG04B" | "CG04D" => None,
                _ => art(resource),
            };
        }
        const RIGHT_WINDOW: [(&str, &str); 6] = [
            ("CGNG13Z", "CGNG13Z_WINDOW_RIGHT"),
            ("CGNG16", "CGNG16_WINDOW_RIGHT"),
            ("CGNG16Z", "CGNG16Z_WINDOW_RIGHT"),
            ("CGNG17Z", "CGNG17Z_WINDOW_RIGHT"),
            ("CGNG31", "CGNG31_WINDOW_RIGHT"),
            ("CGNG33", "CGNG33_WINDOW_RIGHT"),
        ];
        let resource = if background.eq_ignore_ascii_case("BG018") {
            RIGHT_WINDOW
                .iter()
                .find(|(original, _)| original.eq_ignore_ascii_case(resource))
                .map_or(resource, |(_, variant)| *variant)
        } else {
            resource
        };
        art(resource)
    }
}
