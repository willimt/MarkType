//! Publish without replacing an existing path, then update references under
//! their original file guards. A concurrent editor always wins over rollback.

use super::*;
use crate::desktop::files::move_no_replace;
use crate::storage::{save_markdown_guarded, sha256_hex};
use std::borrow::Cow;
use std::io::Write;

impl Change {
    fn bytes(&self, updated: bool) -> Cow<'_, str> {
        let text = if updated { &self.after } else { &self.before };
        if self.bom {
            Cow::Owned(format!("\u{feff}{text}"))
        } else {
            Cow::Borrowed(text)
        }
    }
}

/// A private sibling directory keeps the staging entry on the same volume.
/// Never recursively delete it: an interrupted rollback can leave the only
/// copy of a concurrent writer's version inside.
struct Staging(PathBuf);

impl Staging {
    fn create(parent: &Path) -> Result<Self, String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = parent.join(format!(".marktype-rename-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }

    fn publish(&self, source: &Change, dest: &Path) -> Result<String, String> {
        let bytes = source.bytes(true);
        let temp = self.0.join("new");
        let stage = || -> std::io::Result<()> {
            let mut file = fs::File::create_new(&temp)?;
            file.write_all(bytes.as_bytes())?;
            file.set_permissions(fs::metadata(&source.original.path)?.permissions())?;
            file.sync_all()?;
            drop(file);
            move_no_replace(&temp, dest)
        };
        stage().map_err(|e| format!("{} · {e}", display_path(dest)))?;
        Ok(sha256_hex(bytes.as_bytes()))
    }

    fn retire(&self, plan: &Plan, path: &Path, expected: &str, name: &str) -> Result<(), String> {
        plan.check_file(path)?;
        verify(path, expected, plan.en)?;
        let moved = self.0.join(name);
        move_no_replace(path, &moved).map_err(|e| e.to_string())?;
        // Check the file we actually moved, closing the check/delete race.
        if let Err(error) = verify(&moved, expected, plan.en) {
            if !moved.is_symlink() {
                let _ = move_no_replace(&moved, path);
            }
            return Err(error);
        }
        // A sharing violation here is harmless. Leave the private backup intact.
        let _ = fs::remove_file(moved);
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("new"));
        let _ = fs::remove_dir(&self.0);
    }
}

fn verify(path: &Path, sha: &str, en: bool) -> Result<FileSnapshot, String> {
    let file = read_markdown_file(path).map_err(|e| e.to_string())?;
    if file.snapshot.sha256_hex != sha {
        return Err(changed_open_file(en, path));
    }
    Ok(file.snapshot)
}

impl Plan {
    pub(super) fn commit(&self) -> Result<Vec<FileSnapshot>, String> {
        let source = self.source();
        self.check_file(&self.old)?;
        verify(&self.old, &source.original.sha256_hex, self.en)?;
        if let Some(parent) = self.new.parent()
            && !parent.exists()
        {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let stage = Staging::create(&self.root)?;
        // Most notes contain no self-links. Preserve file identity, hard
        // links, metadata and permissions by moving the original in that case.
        let moved = source.before == source.after;
        let new_sha = if moved {
            move_no_replace(&self.old, &self.new).map_err(|e| e.to_string())?;
            source.original.sha256_hex.clone()
        } else {
            stage.publish(source, &self.new)?
        };
        let mut saved = Vec::with_capacity(self.changes.len());
        let result = (|| {
            saved.push(verify(&self.new, &new_sha, self.en)?);
            for change in self.changes.iter().skip(1) {
                let path = &change.original.path;
                self.check_file(path)?;
                let snapshot =
                    save_markdown_guarded(path, &change.bytes(true), Some(&change.original))
                        .map_err(|e| e.to_string())?;
                saved.push(snapshot);
            }
            // Do not remove the original if an editor changed any of the
            // freshly written files while the other links were being saved.
            for file in &saved {
                self.check_file(&file.path)?;
                verify(&file.path, &file.sha256_hex, self.en)?;
            }
            if !moved {
                stage.retire(self, &self.old, &source.original.sha256_hex, "original")?;
            }
            Ok::<_, String>(())
        })();
        if let Err(error) = result {
            let mut restored = if moved {
                // Never replace a new file created under the original name.
                self.check_file(&self.new).is_ok()
                    && verify(&self.new, &new_sha, self.en).is_ok()
                    && move_no_replace(&self.new, &self.old).is_ok()
            } else {
                self.old.is_file() && !stage.0.join("original").exists()
            };
            for (index, file) in saved.iter().enumerate().skip(1).rev() {
                let change = &self.changes[index];
                if self.check_file(&file.path).is_err()
                    || save_markdown_guarded(&file.path, &change.bytes(false), Some(file)).is_err()
                {
                    restored = false;
                    let backup = stage.0.join(format!("original-{index}.md"));
                    if let Ok(mut f) = fs::File::create_new(backup) {
                        let _ = f.write_all(change.bytes(false).as_bytes());
                        let _ = f.sync_all();
                    }
                }
            }
            if !restored || (!moved && stage.retire(self, &self.new, &new_sha, "unused").is_err()) {
                let folder = if stage
                    .0
                    .read_dir()
                    .is_ok_and(|mut files| files.next().is_some())
                {
                    display_path(&stage.0)
                } else {
                    display_path(&self.new)
                };
                return Err(label(
                    self.en,
                    format!("Rollback was incomplete. Check {folder} before retrying. {error}"),
                    format!("未能完全回滚，请先检查“{folder}”。{error}"),
                ));
            }
            return Err(error);
        }
        Ok(saved)
    }
}
