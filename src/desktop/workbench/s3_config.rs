//! Keep authentication separate from preferences, workspace data and Markdown.

use super::Workbench;
use crate::preferences::{
    ImageDestination, Preferences, S3Settings, StorageProvider, save_preference_changes,
};
use marktype_win::credentials;
use sha2::{Digest, Sha256};

pub(super) fn credential_scope(settings: &S3Settings) -> String {
    // A different upload destination must never silently inherit credentials.
    let bucket = &settings.bucket;
    let region = &settings.region;
    let identity = match settings.provider {
        StorageProvider::S3 => format!("{}\0{bucket}", settings.endpoint.trim_end_matches('/')),
        StorageProvider::TencentCos => format!("cos\0{region}\0{bucket}"),
        StorageProvider::AliyunOss => format!("oss\0{region}\0{bucket}"),
    };
    hex::encode(Sha256::digest(identity))
}

/// Stage only the changed storage preference. A failed preferences write must
/// not replace or delete a key. Recover the saved preference if the key store
/// fails, and publish the new configuration in memory only after both succeed.
fn commit_storage_change(
    baseline: &mut Preferences,
    next: Preferences,
    mut persist: impl FnMut(&Preferences, &Preferences) -> Result<(), String>,
    update_keys: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if next == *baseline {
        return update_keys();
    }
    persist(baseline, &next)?;
    if let Err(error) = update_keys() {
        persist(&next, baseline)?;
        return Err(error);
    }
    *baseline = next;
    Ok(())
}

#[derive(Default)]
pub(super) struct SessionKeys(Option<(String, String, String)>);

impl SessionKeys {
    fn get(&self, scope: &str) -> Option<(String, String)> {
        let (saved, access, secret) = self.0.as_ref()?;
        (scope == saved).then(|| (access.clone(), secret.clone()))
    }
}

impl Workbench {
    fn commit_storage_config(
        &mut self,
        next: Preferences,
        update_keys: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let english = self.prefs.language.is_english();
        commit_storage_change(
            &mut self.prefs_at_last_save,
            next,
            |before, after| {
                if self.preview {
                    return Ok(());
                }
                save_preference_changes(&self.app_data_dir, before, after).map_err(|_| {
                    if english {
                        "Could not save storage settings.".into()
                    } else {
                        "无法保存存储配置。".into()
                    }
                })
            },
            update_keys,
        )
    }

    fn persistent_keys(&self) -> bool {
        cfg!(windows) && !self.preview
    }

    pub(super) fn s3_keys(&self, settings: &S3Settings) -> Result<(String, String), String> {
        let scope = credential_scope(settings);
        let english = self.prefs.language.is_english();
        let pair = if self.persistent_keys() {
            credentials::read_s3_credentials(&scope).map_err(|_| {
                if english {
                    "Cannot access Windows Credential Manager."
                } else {
                    "无法读取 Windows 凭据管理器。"
                }
            })?
        } else {
            self.image_drops.keys.get(&scope)
        };
        pair.ok_or_else(|| {
            if english {
                "Enter both keys for this storage provider and bucket in Media settings.".into()
            } else {
                "请在图片设置中为当前存储服务和存储桶填写两项密钥。".into()
            }
        })
    }

    pub(super) fn has_saved_s3_keys(&self, settings: &S3Settings) -> bool {
        self.s3_keys(settings).is_ok()
    }

    pub(super) fn save_s3_config(
        &mut self,
        settings: S3Settings,
        access: &str,
        secret: &str,
    ) -> Result<(), String> {
        let english = self.prefs.language.is_english();
        crate::desktop::s3::validate(&settings, english)?;
        let replace = !access.is_empty() || !secret.is_empty();
        if replace {
            crate::desktop::s3::validate_credentials(access, secret, english)?;
        } else {
            self.s3_keys(&settings)?;
        }
        let persistent = self.persistent_keys();
        let scope = credential_scope(&settings);
        let mut next = self.prefs_at_last_save.clone();
        next.s3.clone_from(&settings);
        self.commit_storage_config(next, || {
            if !replace || !persistent {
                return Ok(());
            }
            credentials::save_s3_credentials(&scope, access, secret).map_err(|_| {
                if english {
                    "Could not save the keys in Windows Credential Manager.".into()
                } else {
                    "无法将密钥保存到 Windows 凭据管理器。".into()
                }
            })
        })?;
        if replace && !persistent {
            self.image_drops.keys.0 = Some((scope, access.to_owned(), secret.to_owned()));
        }
        if replace || settings != self.prefs.s3 {
            self.image_drops.storage_changed(english);
            self.image_tools.stop_uploads();
        }
        self.prefs.s3 = settings;
        Ok(())
    }

    pub(super) fn forget_s3_credentials(&mut self) -> Result<(), String> {
        let scope = credential_scope(&self.prefs.s3);
        let persistent = self.persistent_keys();
        let english = self.prefs.language.is_english();
        let mut next = self.prefs_at_last_save.clone();
        if self.prefs.image_destination == ImageDestination::Remote {
            next.image_destination = ImageDestination::Local;
        }
        self.commit_storage_config(next, || {
            if !persistent {
                return Ok(());
            }
            credentials::delete_s3_credentials(&scope).map_err(|_| {
                if english {
                    "Could not remove the stored keys.".into()
                } else {
                    "无法移除已保存的密钥。".into()
                }
            })
        })?;
        if self
            .image_drops
            .keys
            .0
            .as_ref()
            .is_some_and(|(stored, _, _)| *stored == scope)
        {
            self.image_drops.keys.0 = None;
        }
        if self.prefs.image_destination == ImageDestination::Remote {
            self.prefs.image_destination = ImageDestination::Local;
        }
        self.image_drops.storage_changed(english);
        self.image_tools.stop_uploads();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_scoped_to_an_endpoint_and_bucket() {
        let mut settings = S3Settings {
            endpoint: "https://storage.example.org/".into(),
            bucket: "articles".into(),
            ..Default::default()
        };
        let scope = credential_scope(&settings);
        assert_eq!(scope.len(), 64);
        let keys = SessionKeys(Some((scope, "test-id".into(), "test-key".into())));
        settings.endpoint.pop();
        settings.prefix = "photos".into();
        assert!(keys.get(&credential_scope(&settings)).is_some());
        settings.bucket = "other".into();
        assert!(keys.get(&credential_scope(&settings)).is_none());
        settings.bucket = "articles".into();
        settings.endpoint = "https://different.example.org".into();
        assert!(keys.get(&credential_scope(&settings)).is_none());
    }

    #[test]
    fn vendor_keys_are_isolated_by_service_region_and_bucket() {
        let mut settings = S3Settings {
            provider: StorageProvider::TencentCos,
            bucket: "notes-1250000000".into(),
            region: "ap-guangzhou".into(),
            ..Default::default()
        };
        let scope = credential_scope(&settings);
        settings.public_base_url = "https://images.example.org".into();
        assert_eq!(scope, credential_scope(&settings));
        settings.region = "ap-shanghai".into();
        assert_ne!(scope, credential_scope(&settings));
        settings.region = "ap-guangzhou".into();
        settings.provider = StorageProvider::AliyunOss;
        assert_ne!(scope, credential_scope(&settings));
        settings.provider = StorageProvider::S3;
        assert_ne!(scope, credential_scope(&settings));
    }

    #[test]
    fn failed_preferences_write_keeps_the_endpoint_and_never_touches_keys() {
        let mut baseline = Preferences::default();
        let mut pending = baseline.clone();
        pending.s3.bucket = "other".into();
        let result = commit_storage_change(
            &mut baseline,
            pending,
            |_, _| Err("disk full".into()),
            || panic!("must not update credentials"),
        );
        assert!(result.is_err());
        assert!(baseline.s3.bucket.is_empty());
    }

    #[test]
    fn failed_key_removal_restores_the_previous_destination() {
        let mut baseline = Preferences {
            image_destination: ImageDestination::Remote,
            ..Default::default()
        };
        let mut saved = baseline.clone();
        let result = commit_storage_change(
            &mut baseline,
            Preferences::default(),
            |before, after| {
                assert_eq!(&saved, before);
                saved.clone_from(after);
                Ok(())
            },
            || Err("key store unavailable".into()),
        );
        assert!(result.is_err());
        assert_eq!(baseline.image_destination, ImageDestination::Remote);
        assert_eq!(saved, baseline);
    }
}
