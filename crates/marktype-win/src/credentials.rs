//! MarkType's S3 keys in the current Windows user's local Credential Manager.
//! This avoids plaintext settings and roaming. Other programs running as the
//! same user may also access generic credentials.

pub use platform::{delete_s3_credentials, read_s3_credentials, save_s3_credentials};

#[cfg(any(windows, test))]
mod format {
    // Keep both keys in the opaque blob, out of the target name and username.
    const PREFIX: &str = "MarkType/S3/v1\0";
    #[cfg(windows)]
    pub(super) const LIMIT: usize =
        windows::Win32::Security::Credentials::CRED_MAX_CREDENTIAL_BLOB_SIZE as usize;
    #[cfg(not(windows))]
    pub(super) const LIMIT: usize = 2560;

    pub(super) fn target(scope: &str) -> Result<Vec<u16>, String> {
        // Never let a configuration supply an arbitrary Credential Manager target.
        if scope.len() != 64 || !scope.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid MarkType S3 credential scope".into());
        }
        Ok(format!("MarkType/S3/{}\0", scope.to_ascii_lowercase())
            .encode_utf16()
            .collect())
    }

    fn valid_key(key: &str) -> bool {
        !key.trim().is_empty() && !key.contains(['\0', '\r', '\n'])
    }

    pub(super) fn encode(access: &str, secret: &str) -> Result<Vec<u8>, String> {
        let length = PREFIX.len() + access.len() + 1 + secret.len();
        if length > LIMIT || !valid_key(access) || !valid_key(secret) {
            return Err("Invalid or oversized S3 credentials".into());
        }
        let mut blob = Vec::with_capacity(length);
        blob.extend_from_slice(PREFIX.as_bytes());
        blob.extend_from_slice(access.as_bytes());
        blob.push(0);
        blob.extend_from_slice(secret.as_bytes());
        Ok(blob)
    }

    pub(super) fn decode(blob: &[u8]) -> Result<(String, String), String> {
        // Do not include the blob or a parser's diagnostic in user-visible errors.
        let (access, secret) = std::str::from_utf8(blob)
            .ok()
            .and_then(|s| s.strip_prefix(PREFIX))
            .and_then(|s| s.split_once('\0'))
            .filter(|(access, secret)| valid_key(access) && valid_key(secret))
            .ok_or("Invalid stored MarkType S3 credentials")?;
        Ok((access.to_owned(), secret.to_owned()))
    }
}

#[cfg(windows)]
mod platform {
    use super::format::{LIMIT, decode, encode, target};
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };
    use windows::core::{PCWSTR, PWSTR};

    fn wipe(bytes: &mut [u8]) {
        for byte in bytes {
            // SAFETY: exclusive, initialized bytes. Volatile stores prevent the
            // compiler from eliding the wipe immediately before deallocation.
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }

    pub fn save_s3_credentials(
        scope: &str,
        access_key: &str,
        secret_key: &str,
    ) -> Result<(), String> {
        let mut name = target(scope)?;
        let mut blob = encode(access_key, secret_key)?;
        let record = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: the terminated target and bounded blob live through the synchronous call.
        let result = unsafe { CredWriteW(&record, 0) };
        wipe(&mut blob);
        result.map_err(|e| format!("Could not save MarkType S3 credentials ({})", e.code()))
    }

    struct ReadRecord(std::ptr::NonNull<CREDENTIALW>);

    impl Drop for ReadRecord {
        fn drop(&mut self) {
            // SAFETY: CredReadW allocates one buffer including all nested fields.
            // This guard owns that allocation and frees it exactly once.
            unsafe { CredFree(self.0.as_ptr().cast()) };
        }
    }

    pub fn read_s3_credentials(scope: &str) -> Result<Option<(String, String)>, String> {
        let name = target(scope)?;
        let mut ptr = std::ptr::null_mut();
        // SAFETY: name is terminated and ptr is a valid out parameter.
        match unsafe { CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut ptr) } {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
            Err(e) => {
                return Err(format!(
                    "Could not read MarkType S3 credentials ({})",
                    e.code()
                ));
            }
        }
        let record = ReadRecord(std::ptr::NonNull::new(ptr).ok_or("Missing S3 credential record")?);
        // SAFETY: a successful CredReadW returned this non-null owned record.
        let data = unsafe { record.0.as_ref() };
        let len = data.CredentialBlobSize as usize;
        if data.CredentialBlob.is_null() || !(1..=LIMIT).contains(&len) {
            return Err("Invalid stored MarkType S3 credentials".into());
        }
        // SAFETY: the blob belongs to the returned buffer and contains exactly
        // CredentialBlobSize bytes. No other reference to its contents escapes.
        let blob = unsafe { std::slice::from_raw_parts_mut(data.CredentialBlob, len) };
        let result = decode(blob);
        wipe(blob);
        result.map(Some)
    }

    pub fn delete_s3_credentials(scope: &str) -> Result<(), String> {
        let name = target(scope)?;
        // SAFETY: only the exact terminated, app-scoped name is passed to Windows.
        match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            Err(e) => Err(format!(
                "Could not delete MarkType S3 credentials ({})",
                e.code()
            )),
        }
    }
}

#[cfg(not(windows))]
mod platform {
    const UNSUPPORTED: &str = "Windows Credential Manager is unavailable on this platform";

    pub fn save_s3_credentials(_: &str, _: &str, _: &str) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub fn read_s3_credentials(_: &str) -> Result<Option<(String, String)>, String> {
        Err(UNSUPPORTED.into())
    }

    pub fn delete_s3_credentials(_: &str) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }
}

#[cfg(test)]
mod tests {
    // Exercise only the in-memory representation. Never touch a real credential store.
    use super::format::{LIMIT, decode, encode, target};

    #[test]
    fn names_are_scoped_and_terminated() {
        let scope = "aB".repeat(32);
        let name = target(&scope).unwrap();
        assert_eq!(
            String::from_utf16(&name).unwrap(),
            format!("MarkType/S3/{}\0", scope.to_ascii_lowercase())
        );
        assert_ne!(name, target(&"1".repeat(64)).unwrap());
        for bad in [
            "",
            "other/target",
            &"0".repeat(63),
            &"x".repeat(64),
            &"0\0".repeat(32),
        ] {
            assert!(target(bad).is_err());
        }
    }

    #[test]
    fn keys_round_trip_and_respect_the_blob_byte_limit() {
        let access = "access-example";
        let secret = "sample/密钥+==";
        let blob = encode(access, secret).unwrap();
        assert_eq!(decode(&blob).unwrap(), (access.into(), secret.into()));
        let full = format!("{secret}{}", "X".repeat(LIMIT - blob.len()));
        assert_eq!(encode(access, &full).unwrap().len(), LIMIT);
        assert!(encode(access, &(full + "x")).is_err());
    }

    #[test]
    fn malformed_data_is_rejected_without_echoing_keys() {
        for bad in ["", " ", "a\0b", "a\nb", "a\rb"] {
            assert!(encode("fake-access", bad).is_err());
            assert!(encode(bad, "fake-secret").is_err());
        }
        let mut blob = encode("fake-access", "fake-secret").unwrap();
        blob.push(0);
        assert!(!decode(&blob).unwrap_err().contains("fake-"));
        assert!(decode(b"unrecognized record").is_err());
        assert!(decode(&[0xff]).is_err());
    }
}
