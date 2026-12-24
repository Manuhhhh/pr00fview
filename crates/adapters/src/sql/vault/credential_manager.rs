//! The keyring through the Credential Manager of Windows, which encrypts for the user.
use std::{ptr, slice};

use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
            CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
        },
    },
    core::{Error, HSTRING, PWSTR},
};

use super::{Keyring, Login, Vault};
use crate::sha256::sha256_hex;

/// The name of an entry. Windows does not tell capitals apart in it and a database does, so
/// the digest is what identifies the login; the rest is for whoever reads the list.
fn target(login: &Login) -> HSTRING {
    let Login {
        host,
        port,
        user,
        database,
    } = login;
    // Written so that no two logins read the same.
    let exact = format!("{:?}", [host, port, user, database]);
    let digest = sha256_hex(exact.as_bytes());
    HSTRING::from(format!(
        "Pr00fview SQL {digest} {user}@{host}:{port}/{database}"
    ))
}

fn missing(error: &Error) -> bool {
    error.code() == ERROR_NOT_FOUND.to_hresult()
}

impl Vault for Keyring {
    fn read(&self, login: &Login) -> Result<Option<String>, String> {
        let mut found: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: the name outlives the call, which writes `found` only when it succeeds.
        match unsafe { CredReadW(&target(login), CRED_TYPE_GENERIC, None, &mut found) } {
            Ok(()) => {}
            Err(e) if missing(&e) => return Ok(None),
            Err(e) => return Err(e.message()),
        }
        // SAFETY: the call gave a valid entry, whose bytes live until it is freed, once. An
        // empty password may come without bytes.
        let bytes = unsafe {
            let entry = &*found;
            let bytes = match entry.CredentialBlob.is_null() {
                true => Vec::new(),
                false => {
                    let length = entry.CredentialBlobSize as usize;
                    slice::from_raw_parts(entry.CredentialBlob, length).to_vec()
                }
            };
            CredFree(found.cast());
            bytes
        };
        let text = String::from_utf8(bytes);
        text.map(Some)
            .map_err(|_| "the password in the keyring is not text".into())
    }

    fn save(&self, login: &Login, password: &str) -> Result<(), String> {
        let length = u32::try_from(password.len())
            .ok()
            .filter(|&length| length <= CRED_MAX_CREDENTIAL_BLOB_SIZE)
            .ok_or("the password is too long for the keyring")?;
        let name = target(login);
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_ptr().cast_mut()),
            CredentialBlobSize: length,
            CredentialBlob: password.as_ptr().cast_mut(),
            // Of this user on this computer: it does not travel with a roaming profile.
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..CREDENTIALW::default()
        };
        // SAFETY: the name and the password outlive the call, which only reads them.
        unsafe { CredWriteW(&entry, 0) }.map_err(|e| e.message())
    }

    fn forget(&self, login: &Login) -> Result<(), String> {
        // SAFETY: the name outlives the call.
        match unsafe { CredDeleteW(&target(login), CRED_TYPE_GENERIC, None) } {
            Err(e) if !missing(&e) => Err(e.message()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(host: &str, user: &str) -> Login {
        Login {
            host: host.into(),
            port: "5432".into(),
            user: user.into(),
            database: "shop".into(),
        }
    }

    #[test]
    fn every_login_has_an_entry_of_its_own_even_ignoring_capitals() {
        let name = |host, user| target(&login(host, user)).to_string().to_lowercase();
        let all = [
            name("server", "ana"),
            name("server", "Ana"),
            name("b@server", "a"),
            name("server", "a@b"),
        ];
        for (at, one) in all.iter().enumerate() {
            assert!(!all[at + 1..].contains(one), "{one}");
        }
        assert_eq!(name("server", "ana"), all[0]);
    }

    #[test]
    fn a_password_that_does_not_fit_is_refused_before_writing() {
        let long = "x".repeat(CRED_MAX_CREDENTIAL_BLOB_SIZE as usize + 1);
        let answer = Keyring.save(&login("server", "ana"), &long);
        assert_eq!(
            answer,
            Err("the password is too long for the keyring".into())
        );
    }
}
