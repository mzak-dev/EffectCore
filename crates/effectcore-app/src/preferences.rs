use std::path::Path;
use std::{fs, io};

use serde::{Deserialize, Serialize};

/// Choices that stay from one start to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Preferences {
    /// Most graphics memory for remembered frames in megabytes.
    pub(crate) memory_limit: u32,
}

impl Preferences {
    /// The choices of the last time, unless there are none that make sense.
    pub(crate) fn read(path: &Path) -> Option<Self> {
        let kept: Self = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        (1024..=8192).contains(&kept.memory_limit).then_some(kept)
    }

    pub(crate) fn write(self, path: &Path) -> io::Result<()> {
        fs::write(path, serde_json::to_vec(&self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_come_back_and_nonsense_is_ignored() {
        let path = std::env::temp_dir().join(format!("effectcore-preferences-{}", std::process::id()));
        assert_eq!(Preferences::read(&path), None);
        let choice = Preferences { memory_limit: 4096 };
        choice.write(&path).expect("written");
        assert_eq!(Preferences::read(&path), Some(choice));
        for nonsense in ["{", r#"{"memory_limit":7}"#] {
            fs::write(&path, nonsense).expect("written");
            assert_eq!(Preferences::read(&path), None);
        }
        fs::remove_file(&path).expect("removed");
    }
}
