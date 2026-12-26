// Copyright 2019-2023 Tauri Programme within The Commons Conservancy
// Copyright 2023-2023 CrabNebula Ltd.
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{
    cmp::Ordering,
    ffi::OsString,
    fs::File,
    io::prelude::*,
    path::{Path, PathBuf},
    process::Command,
};

use serde::Deserialize;

use crate::{config::MacOsNotarizationCredentials, shell::CommandExt, Config, Error};

// Own only the keychain created for this invocation. The directory also
// contains the imported certificate and is removed after keychain cleanup.
struct SigningKeychain {
    _directory: tempfile::TempDir,
    path: PathBuf,
}

impl Drop for SigningKeychain {
    fn drop(&mut self) {
        if let Err(error) = Command::new("/usr/bin/security")
            .arg("delete-keychain")
            .arg(&self.path)
            .output_ok()
        {
            tracing::warn!("Could not delete temporary signing keychain: {error}");
        }
    }
}

fn setup_keychain(
    certificate_encoded: OsString,
    certificate_password: OsString,
) -> crate::Result<SigningKeychain> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("signing.keychain-db");
    let cert_path = directory.path().join("cert.p12");
    let input = directory.path().join("certificate.txt");
    let mut file = File::create(&input)?;
    file.write_all(certificate_encoded.as_encoded_bytes())?;
    drop(file);
    Command::new("/usr/bin/base64")
        .args(["--decode", "-i"])
        .arg(&input)
        .arg("-o")
        .arg(&cert_path)
        .output_ok()
        .map_err(Error::FailedToDecodeCert)?;

    let password = uuid::Uuid::new_v4().to_string();
    Command::new("/usr/bin/security")
        .args(["create-keychain", "-p", &password])
        .arg(&path)
        .output_ok()
        .map_err(Error::FailedToCreateKeyChain)?;
    let keychain = SigningKeychain {
        _directory: directory,
        path,
    };
    Command::new("/usr/bin/security")
        .args(["unlock-keychain", "-p", &password])
        .arg(&keychain.path)
        .output_ok()
        .map_err(Error::FailedToUnlockKeyChain)?;
    Command::new("/usr/bin/security")
        .arg("import")
        .arg(&cert_path)
        .arg("-k")
        .arg(&keychain.path)
        .arg("-P")
        .arg(certificate_password)
        .args([
            "-T",
            "/usr/bin/codesign",
            "-T",
            "/usr/bin/pkgbuild",
            "-T",
            "/usr/bin/productbuild",
        ])
        .output_ok()
        .map_err(Error::FailedToImportCert)?;
    Command::new("/usr/bin/security")
        .args(["set-keychain-settings", "-t", "3600", "-u"])
        .arg(&keychain.path)
        .output_ok()
        .map_err(Error::FailedToSetKeychainSettings)?;
    Command::new("/usr/bin/security")
        .args([
            "set-key-partition-list",
            "-S",
            "apple-tool:,apple:,codesign:",
            "-s",
            "-k",
            &password,
        ])
        .arg(&keychain.path)
        .output_ok()
        .map_err(Error::FailedToSetKeyPartitionList)?;
    Ok(keychain)
}

#[derive(Debug, PartialEq, Eq)]
pub struct SignTarget {
    pub path: PathBuf,
    pub is_native_binary: bool,
}

impl Ord for SignTarget {
    fn cmp(&self, other: &Self) -> Ordering {
        let self_count = self.path.components().count();
        let other_count = other.path.components().count();

        // Sort by path depth (note that we compare other to self, not self to other) so
        // that longer paths have a smaller value!
        other_count.cmp(&self_count)
    }
}

impl PartialOrd for SignTarget {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[tracing::instrument(level = "trace", skip(config))]
pub fn try_sign(targets: Vec<SignTarget>, identity: &str, config: &Config) -> crate::Result<()> {
    let certificate_encoded = config
        .macos()
        .and_then(|m| m.signing_certificate.clone())
        .or_else(|| std::env::var_os("APPLE_CERTIFICATE"));

    let certificate_password = config
        .macos()
        .and_then(|m| m.signing_certificate_password.clone())
        .or_else(|| std::env::var_os("APPLE_CERTIFICATE_PASSWORD"));

    let packager_keychain = if let (Some(certificate_encoded), Some(certificate_password)) =
        (certificate_encoded, certificate_password)
    {
        Some(setup_keychain(certificate_encoded, certificate_password)?)
    } else {
        None
    };

    for target in targets {
        sign(
            &target.path,
            identity,
            config,
            target.is_native_binary,
            packager_keychain
                .as_ref()
                .map(|keychain| keychain.path.as_path()),
        )?;
    }

    Ok(())
}

#[tracing::instrument(level = "trace", skip(config))]
fn sign(
    path_to_sign: &Path,
    identity: &str,
    config: &Config,
    is_native_binary: bool,
    packager_keychain: Option<&Path>,
) -> crate::Result<()> {
    tracing::info!(
        "Codesigning {} with identity \"{}\"",
        path_to_sign.display(),
        identity
    );

    let mut command = Command::new("/usr/bin/codesign");
    command.args(["--force", "-s", identity]);
    if let Some(path) = packager_keychain {
        command.arg("--keychain").arg(path);
    }

    if let Some(entitlements_path) = config.macos().and_then(|macos| macos.entitlements.as_ref()) {
        command.arg("--entitlements").arg(entitlements_path);
    }

    if is_native_binary {
        command.args(["--options", "runtime"]);
    }

    command
        .arg("--timestamp")
        .arg(path_to_sign)
        .output_ok()
        .map_err(Error::FailedToRunCodesign)?;

    Ok(())
}

#[derive(Deserialize, Debug)]
struct NotarytoolSubmitOutput {
    id: String,
    status: String,
    message: String,
}

#[tracing::instrument(level = "trace", skip(config, auth))]
pub fn notarize(
    app_bundle_path: PathBuf,
    auth: MacOsNotarizationCredentials,
    config: &Config,
) -> crate::Result<()> {
    let bundle_stem = app_bundle_path
        .file_stem()
        .ok_or_else(|| Error::FailedToExtractFilename(app_bundle_path.clone()))?;

    let tmp_dir = tempfile::tempdir()?;
    let zip_path = tmp_dir
        .path()
        .join(format!("{}.zip", bundle_stem.to_string_lossy()));

    let app_bundle_path_str = app_bundle_path.to_string_lossy().to_string();
    let zip_path_str = zip_path.to_string_lossy().to_string();
    let zip_args = vec![
        "-c",
        "-k",
        "--keepParent",
        "--sequesterRsrc",
        &app_bundle_path_str,
        &zip_path_str,
    ];

    // use ditto to create a PKZip almost identical to Finder
    // this remove almost 99% of false alarm in notarization
    Command::new("ditto")
        .args(zip_args)
        .output_ok()
        .map_err(Error::FailedToRunDitto)?;

    // sign the zip file
    if let Some(identity) = &config
        .macos()
        .and_then(|macos| macos.signing_identity.as_ref())
    {
        try_sign(
            vec![SignTarget {
                path: zip_path.clone(),
                is_native_binary: false,
            }],
            identity,
            config,
        )?;
    };

    let zip_path_str = zip_path.to_string_lossy().to_string();

    let notarize_args = vec![
        "notarytool",
        "submit",
        &zip_path_str,
        "--wait",
        "--output-format",
        "json",
    ];

    tracing::info!("Notarizing {}", app_bundle_path.display());

    let output = Command::new("xcrun")
        .args(notarize_args)
        .notarytool_args(&auth)
        .output_ok()
        .map_err(Error::FailedToRunXcrun)?;

    if !output.status.success() {
        return Err(Error::FailedToNotarize);
    }

    let output_str = String::from_utf8_lossy(&output.stdout);
    if let Ok(submit_output) = serde_json::from_str::<NotarytoolSubmitOutput>(&output_str) {
        let log_message = format!(
            "Finished with status {} for id {} ({})",
            submit_output.status, submit_output.id, submit_output.message
        );
        if submit_output.status == "Accepted" {
            tracing::info!("Notarizing {}", log_message);
            staple_app(app_bundle_path)?;
            Ok(())
        } else if let Ok(output) = Command::new("xcrun")
            .args(["notarytool", "log"])
            .arg(&submit_output.id)
            .notarytool_args(&auth)
            .output_ok()
        {
            Err(Error::NotarizeRejected(format!(
                "{log_message}\nLog:\n{}",
                String::from_utf8_lossy(&output.stdout),
            )))
        } else {
            Err(Error::NotarizeRejected(log_message))
        }
    } else {
        Err(Error::FailedToParseNotarytoolOutput(
            output_str.into_owned(),
        ))
    }
}

fn staple_app(app_bundle_path: PathBuf) -> crate::Result<()> {
    let filename = app_bundle_path
        .file_name()
        .ok_or_else(|| Error::FailedToExtractFilename(app_bundle_path.clone()))?
        .to_string_lossy()
        .to_string();

    let app_bundle_path_dir = app_bundle_path
        .parent()
        .ok_or_else(|| Error::ParentDirNotFound(app_bundle_path.clone()))?;

    Command::new("xcrun")
        .args(vec!["stapler", "staple", "-v", &filename])
        .current_dir(app_bundle_path_dir)
        .output_ok()
        .map_err(Error::FailedToRunXcrun)?;

    Ok(())
}

pub trait NotarytoolCmdExt {
    fn notarytool_args(&mut self, auth: &MacOsNotarizationCredentials) -> &mut Self;
}

impl NotarytoolCmdExt for Command {
    fn notarytool_args(&mut self, auth: &MacOsNotarizationCredentials) -> &mut Self {
        match auth {
            MacOsNotarizationCredentials::AppleId {
                apple_id,
                password,
                team_id,
            } => {
                self.arg("--apple-id")
                    .arg(apple_id)
                    .arg("--password")
                    .arg(password)
                    .arg("--team-id")
                    .arg(team_id);

                self
            }
            MacOsNotarizationCredentials::ApiKey {
                key_id,
                key_path,
                issuer,
            } => self
                .arg("--key-id")
                .arg(key_id)
                .arg("--key")
                .arg(key_path)
                .arg("--issuer")
                .arg(issuer),
            MacOsNotarizationCredentials::KeychainProfile { keychain_profile } => {
                self.arg("--keychain-profile").arg(keychain_profile)
            }
        }
    }
}

#[tracing::instrument(level = "trace")]
pub fn notarize_auth() -> crate::Result<MacOsNotarizationCredentials> {
    if let Some(keychain_profile) = std::env::var_os("APPLE_KEYCHAIN_PROFILE") {
        Ok(MacOsNotarizationCredentials::KeychainProfile { keychain_profile })
    } else {
        match (
            std::env::var_os("APPLE_ID"),
            std::env::var_os("APPLE_PASSWORD"),
            std::env::var_os("APPLE_TEAM_ID"),
        ) {
            (Some(apple_id), Some(password), Some(team_id)) => {
                Ok(MacOsNotarizationCredentials::AppleId {
                    apple_id,
                    password,
                    team_id,
                })
            }
            _ => {
                match (
                    std::env::var_os("APPLE_API_KEY"),
                    std::env::var_os("APPLE_API_ISSUER"),
                    std::env::var("APPLE_API_KEY_PATH"),
                ) {
                    (Some(key_id), Some(issuer), Ok(key_path)) => {
                        Ok(MacOsNotarizationCredentials::ApiKey {
                            key_id,
                            key_path: key_path.into(),
                            issuer,
                        })
                    }
                    (Some(key_id), Some(issuer), Err(_)) => {
                        let mut api_key_file_name = OsString::from("AuthKey_");
                        api_key_file_name.push(&key_id);
                        api_key_file_name.push(".p8");
                        let mut key_path = None;

                        let mut search_paths = vec!["./private_keys".into()];
                        if let Some(home_dir) = dirs::home_dir() {
                            search_paths.push(home_dir.join("private_keys"));
                            search_paths.push(home_dir.join(".private_keys"));
                            search_paths.push(home_dir.join(".appstoreconnect/private_keys"));
                        }

                        for folder in search_paths {
                            if let Some(path) = find_api_key(folder, &api_key_file_name) {
                                key_path = Some(path);
                                break;
                            }
                        }

                        if let Some(key_path) = key_path {
                            Ok(MacOsNotarizationCredentials::ApiKey {
                                key_id,
                                key_path,
                                issuer,
                            })
                        } else {
                            Err(Error::ApiKeyMissing {
                                filename: api_key_file_name
                                    .into_string()
                                    .expect("failed to convert api_key_file_name to string"),
                            })
                        }
                    }
                    _ => Err(Error::MissingNotarizeAuthVars),
                }
            }
        }
    }
}

fn find_api_key(folder: PathBuf, file_name: &OsString) -> Option<PathBuf> {
    let path = folder.join(file_name);
    if path.exists() {
        Some(path)
    } else {
        None
    }
}
