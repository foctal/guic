// Copyright 2019-2023 Tauri Programme within The Commons Conservancy
// Copyright 2023-2023 CrabNebula Ltd.
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! # guic-packager-updater
//!
//! Signed updates for applications packaged with [guic-packager](https://docs.rs/guic-packager).
//!
//! Run these blocking operations outside the UI thread. Use [`UpdaterBuilder`] to
//! configure headers, timeouts, or a custom target.
//!
//! ```no_run
//! use guic_packager_updater::{check_update, Config};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let config = Config {
//!     endpoints: vec!["https://updates.example.com/latest.json".parse()?],
//!     pubkey: "YOUR_BASE64_ENCODED_PUBLIC_KEY".into(),
//!     ..Default::default()
//! };
//! if let Some(update) = check_update("1.0.0".parse()?, config)? {
//!     update.download_and_install()?;
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ## Endpoints
//!
//! A URL such as `https://updates.example.com/{{target}}/{{arch}}/{{current_version}}`
//! expands to `https://updates.example.com/windows/x86_64/1.0.0`.
//! The updater tries endpoints in order until it receives a valid release or
//! HTTP 204 (no update). Return HTTP 200 with a JSON object describing either
//! all platforms or the requested target.
//!
//! Supply a semantic `version` (an initial `v` is optional), an HTTPS `url`,
//! a `signature` containing the contents of the generated `.sig` file, and a
//! `format` of `app`, `appimage`, `nsis`, or `wix`. Optional fields include
//! release `notes` and an RFC 3339 `pub_date`.
//!
//! ```json
//! {
//!   "version": "1.1.0",
//!   "url": "https://updates.example.com/example.AppImage",
//!   "signature": "<base64 signature>",
//!   "format": "appimage"
//! }
//! ```
//!
//! For a shared feed, move `url`, `signature`, and `format` into each entry
//! under `platforms`. The default key is `<os>-<arch>`.
//!
//! ```json
//! {
//!   "version": "1.1.0",
//!   "platforms": {
//!     "macos-aarch64": {
//!       "url": "https://updates.example.com/example.app.tar.gz",
//!       "signature": "<base64 signature>",
//!       "format": "app"
//!     },
//!     "windows-x86_64": {
//!       "url": "https://updates.example.com/example.msi",
//!       "signature": "<base64 signature>",
//!       "format": "wix"
//!     }
//!   }
//! }
//! ```
//!
//! ## Installation
//!
//! [`Update::download`] and [`Update::install`] both verify the payload.
//! Use [`Update::download_and_install`] to verify once. On Windows, installation
//! starts an external process and exits the application. See [`WindowsConfig`]
//! for installer arguments and interaction modes.
//!
//! ## Transport
//!
//! Use HTTPS for feeds and payloads. Debug builds allow HTTP for local testing.
//! Release builds require an explicit [`Config::dangerous_insecure_transport_protocol`]
//! opt-in for HTTP. HTTPS requests cannot redirect to HTTP. The redirect limit
//! is five hops.

#![deny(missing_docs)]

use base64::Engine;
use guic_packager_utils::current_exe::current_exe;
use http::{
    header::{ACCEPT, USER_AGENT},
    HeaderName,
};
use minisign_verify::{PublicKey, Signature};
use percent_encoding::{AsciiSet, CONTROLS};
use reqwest::{
    blocking::Client,
    header::{HeaderMap, HeaderValue},
    StatusCode,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
use time::OffsetDateTime;
use url::Url;

mod custom_serialization;
mod error;
#[cfg(target_os = "macos")]
mod macos;

pub use crate::error::*;
pub use http;
pub use reqwest;
pub use semver;
pub use url;

/// Install modes for the Windows update.
#[derive(Debug, PartialEq, Eq, Clone, Default, Deserialize, Serialize)]
pub enum WindowsUpdateInstallMode {
    /// Specifies there's a basic UI during the installation process, including a final dialog box at the end.
    BasicUi,
    /// The quiet mode means there's no user interaction required.
    /// Requires admin privileges if the installer does.
    Quiet,
    /// Specifies unattended mode, which means the installation only shows a progress bar.
    #[default]
    Passive,
}

impl WindowsUpdateInstallMode {
    /// Returns the associated `msiexec.exe` arguments.
    pub fn msiexec_args(&self) -> &'static [&'static str] {
        match self {
            Self::BasicUi => &["/qb+"],
            Self::Quiet => &["/quiet"],
            Self::Passive => &["/passive"],
        }
    }

    /// Returns the associated nsis arguments.
    pub fn nsis_args(&self) -> &'static [&'static str] {
        match self {
            Self::Passive => &["/P", "/R"],
            Self::Quiet => &["/S", "/R"],
            _ => &[],
        }
    }
}

/// The updater configuration for Windows.
#[derive(Debug, Default, PartialEq, Eq, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsConfig {
    /// Additional arguments given to the NSIS or WiX installer.
    pub installer_args: Option<Vec<String>>,
    /// The installation mode for the update on Windows. Defaults to `passive`.
    pub install_mode: Option<WindowsUpdateInstallMode>,
}

/// Updater configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// The updater endpoints.
    ///
    /// Each endpoint optionally could have `{{arch}}`, `{{target}}` or `{{current_version}}`
    /// which will be detected and replaced with the appropriate value before making a request to the endpoint.
    ///
    /// - `{{current_version}}`: The version of the app that is requesting the update.
    /// - `{{target}}`: The operating system name (one of `linux`, `windows` or `macos`).
    /// - `{{arch}}`: The architecture of the machine (one of `x86_64`, `i686`, `aarch64` or `armv7`).
    pub endpoints: Vec<Url>,
    /// Signature public key.
    pub pubkey: String,
    /// The Windows configuration for the updater.
    pub windows: Option<WindowsConfig>,
    /// Allow the updater to discover, retrieve and download updates over insecure (plain `http`)
    /// transport in **release** builds.
    ///
    /// By default the updater enforces HTTPS for all update endpoints and download URLs and refuses
    /// to follow redirects that downgrade from `https` to `http`. No host is exempt — not even
    /// loopback addresses. Plain `http` is allowed in debug builds (with a warning) so local
    /// development and testing keep working.
    ///
    /// Enabling this is **dangerous**: it exposes the update process to network attackers who can
    /// redirect, replay or substitute update traffic. Only enable it for trusted, isolated networks.
    #[serde(default)]
    pub dangerous_insecure_transport_protocol: bool,
}

/// Supported update format
#[derive(Debug, Serialize, Copy, Clone)]
pub enum UpdateFormat {
    /// The NSIS installer (.exe).
    Nsis,
    /// The Microsoft Software Installer (.msi) through WiX Toolset.
    Wix,
    /// The Linux AppImage package (.AppImage).
    AppImage,
    /// The macOS application bundle (.app).
    App,
}

impl std::fmt::Display for UpdateFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                UpdateFormat::Nsis => "nsis",
                UpdateFormat::Wix => "wix",
                UpdateFormat::AppImage => "appimage",
                UpdateFormat::App => "app",
            }
        )
    }
}

/// Information about a release
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ReleaseManifestPlatform {
    /// Download URL for the platform
    pub url: Url,
    /// Signature for the platform
    pub signature: String,
    /// Update format
    pub format: UpdateFormat,
}

/// Information about a release data.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum RemoteReleaseData {
    /// Dynamic release data based on the platform the update has been requested from.
    Dynamic(ReleaseManifestPlatform),
    /// A map of release data for each platform, where the key is `<platform>-<arch>`.
    Static {
        /// A map of release data for each platform, where the key is `<platform>-<arch>`.
        platforms: HashMap<String, ReleaseManifestPlatform>,
    },
}

/// Information about a release returned by the remote update server.
///
/// This type can have one of two shapes: Server Format (Dynamic Format) and Static Format.
#[derive(Debug, Clone)]
pub struct RemoteRelease {
    /// Version to install.
    pub version: Version,
    /// Release notes.
    pub notes: Option<String>,
    /// Release date.
    pub pub_date: Option<OffsetDateTime>,
    /// Release data.
    pub data: RemoteReleaseData,
}

impl RemoteRelease {
    /// The release's download URL for the given target.
    pub fn download_url(&self, target: &str) -> Result<&Url> {
        match self.data {
            RemoteReleaseData::Dynamic(ref platform) => Ok(&platform.url),
            RemoteReleaseData::Static { ref platforms } => platforms
                .get(target)
                .map_or(Err(Error::TargetNotFound(target.to_string())), |p| {
                    Ok(&p.url)
                }),
        }
    }

    /// The release's signature for the given target.
    pub fn signature(&self, target: &str) -> Result<&String> {
        match self.data {
            RemoteReleaseData::Dynamic(ref platform) => Ok(&platform.signature),
            RemoteReleaseData::Static { ref platforms } => platforms
                .get(target)
                .map_or(Err(Error::TargetNotFound(target.to_string())), |platform| {
                    Ok(&platform.signature)
                }),
        }
    }

    /// The release's update format for the given target.
    pub fn format(&self, target: &str) -> Result<UpdateFormat> {
        match self.data {
            RemoteReleaseData::Dynamic(ref platform) => Ok(platform.format),
            RemoteReleaseData::Static { ref platforms } => platforms
                .get(target)
                .map_or(Err(Error::TargetNotFound(target.to_string())), |platform| {
                    Ok(platform.format)
                }),
        }
    }
}

/// An [`Updater`] builder.
pub struct UpdaterBuilder {
    current_version: Version,
    config: Config,
    version_comparator: Option<Box<dyn Fn(Version, RemoteRelease) -> bool + Send + Sync>>,
    executable_path: Option<PathBuf>,
    target: Option<String>,
    headers: HeaderMap,
    timeout: Option<Duration>,
}

impl UpdaterBuilder {
    /// Create a new updater builder request.
    pub fn new(current_version: Version, config: crate::Config) -> Self {
        Self {
            current_version,
            config,
            version_comparator: None,
            executable_path: None,
            target: None,
            headers: Default::default(),
            timeout: None,
        }
    }

    /// A custom function to compare whether a new version exists or not.
    pub fn version_comparator<F: Fn(Version, RemoteRelease) -> bool + Send + Sync + 'static>(
        mut self,
        f: F,
    ) -> Self {
        self.version_comparator = Some(Box::new(f));
        self
    }

    /// Specify a public key to use when checking if the update is valid.
    pub fn pub_key(mut self, pub_key: impl Into<String>) -> Self {
        self.config.pubkey = pub_key.into();
        self
    }

    /// Specify the target to request an update for.
    pub fn target(mut self, target: impl Into<String>) -> Self {
        self.target.replace(target.into());
        self
    }

    /// Specify the endpoints where an update will be requested from.
    pub fn endpoints(mut self, endpoints: Vec<Url>) -> Self {
        self.config.endpoints = endpoints;
        self
    }

    /// Specify the path to the current executable where the updater will try to update in the same directory.
    pub fn executable_path<P: AsRef<Path>>(mut self, p: P) -> Self {
        self.executable_path.replace(p.as_ref().into());
        self
    }

    /// Adds a header to both feed requests and package downloads.
    /// Only use credentials that may be sent to all configured download hosts.
    pub fn header<K, V>(mut self, key: K, value: V) -> Result<Self>
    where
        HeaderName: TryFrom<K>,
        <HeaderName as TryFrom<K>>::Error: Into<http::Error>,
        HeaderValue: TryFrom<V>,
        <HeaderValue as TryFrom<V>>::Error: Into<http::Error>,
    {
        let key: std::result::Result<HeaderName, http::Error> = key.try_into().map_err(Into::into);
        let value: std::result::Result<HeaderValue, http::Error> =
            value.try_into().map_err(Into::into);
        self.headers.insert(key?, value?);

        Ok(self)
    }

    /// Specify a timeout for the updater request.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Allow the updater to discover, retrieve and download updates over insecure (plain `http`)
    /// transport in **release** builds. Equivalent to setting
    /// [`Config::dangerous_insecure_transport_protocol`].
    ///
    /// By default the updater enforces HTTPS for all update endpoints and download URLs and refuses
    /// to follow redirects that downgrade from `https` to `http`. No host is exempt — not even
    /// loopback addresses. Plain `http` is allowed in debug builds (with a warning) so local
    /// development and testing keep working.
    ///
    /// Enabling this is **dangerous**: it exposes the update process to network attackers who can
    /// redirect, replay or substitute update traffic. Only enable it for trusted, isolated networks.
    pub fn dangerous_insecure_transport_protocol(mut self, allow: bool) -> Self {
        self.config.dangerous_insecure_transport_protocol = allow;
        self
    }

    /// Specify custom installer args on Windows.
    pub fn installer_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if self.config.windows.is_none() {
            self.config.windows.replace(Default::default());
        }
        self.config
            .windows
            .as_mut()
            .unwrap()
            .installer_args
            .replace(args.into_iter().map(Into::into).collect());
        self
    }

    /// Build the updater.
    pub fn build(self) -> Result<Updater> {
        if self.config.endpoints.is_empty() {
            return Err(Error::EmptyEndpoints);
        };

        let arch = get_updater_arch().ok_or(Error::UnsupportedArch)?;
        let (target, json_target) = if let Some(target) = self.target {
            (target.clone(), target)
        } else {
            let target = get_updater_target().ok_or(Error::UnsupportedOs)?;
            (target.to_string(), format!("{target}-{arch}"))
        };

        let executable_path = match self.executable_path {
            Some(p) => p,
            #[cfg(not(any(windows, target_os = "macos")))]
            None => {
                if let Some(appimage) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
                    appimage
                } else {
                    current_exe()?
                }
            }
            #[cfg(any(windows, target_os = "macos"))]
            _ => current_exe()?,
        };

        // Get the extract_path from the provided executable_path
        #[cfg(any(windows, target_os = "macos"))]
        let extract_path = extract_path_from_executable(&executable_path)?;
        #[cfg(not(any(windows, target_os = "macos")))]
        let extract_path = executable_path;

        Ok(Updater {
            config: self.config,
            current_version: self.current_version,
            version_comparator: self.version_comparator,
            timeout: self.timeout,
            arch,
            target,
            json_target,
            headers: self.headers,
            extract_path,
        })
    }
}

/// A type that can check for updates and created by [`UpdaterBuilder`].
pub struct Updater {
    config: Config,
    current_version: Version,
    version_comparator: Option<Box<dyn Fn(Version, RemoteRelease) -> bool + Send + Sync>>,
    timeout: Option<Duration>,
    arch: &'static str,
    // The `{{target}}` variable we replace in the endpoint
    target: String,
    // The value we search if the updater server returns a JSON with the `platforms` object
    json_target: String,
    headers: HeaderMap,
    extract_path: PathBuf,
}

impl Updater {
    /// Checks the configured feeds in order and returns the available update, if any.
    pub fn check(&self) -> Result<Option<Update>> {
        let mut headers = self.headers.clone();
        if !headers.contains_key(ACCEPT) {
            headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        }

        let mut remote_release: Option<RemoteRelease> = None;
        let mut last_error: Option<Error> = None;

        #[cfg(feature = "rustls-tls")]
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            // This can only fail if there is already a default provider which we checked for already.
            let _ = rustls::crypto::ring::default_provider().install_default();
        }

        let dangerous_insecure = self.config.dangerous_insecure_transport_protocol;
        let client = http_client(dangerous_insecure)?;

        let version = self.current_version.to_string();
        let version = version.as_bytes();
        const CONTROLS_ADD: &AsciiSet = &CONTROLS.add(b'+');
        let encoded_version = percent_encoding::percent_encode(version, CONTROLS_ADD);
        let encoded_version = encoded_version.to_string();

        for url in &self.config.endpoints {
            let url: Url = url
                .to_string()
                // url::Url automatically url-encodes the path components
                .replace("%7B%7Bcurrent_version%7D%7D", &encoded_version)
                .replace("%7B%7Btarget%7D%7D", &self.target)
                .replace("%7B%7Barch%7D%7D", self.arch)
                // but not query parameters
                .replace("{{current_version}}", &encoded_version)
                .replace("{{target}}", &self.target)
                .replace("{{arch}}", self.arch)
                .parse()?;

            // Reject insecure (non-HTTPS) endpoints unless explicitly allowed (debug build or the
            // `dangerous_insecure_transport_protocol` opt-in).
            if let Err(err) = ensure_secure_url(&url, dangerous_insecure) {
                log::error!("Skipping insecure update endpoint");
                last_error = Some(err);
                continue;
            }

            let mut request = client.get(url).headers(headers.clone());
            if let Some(timeout) = self.timeout {
                request = request.timeout(timeout);
            }
            let response = request
                .send()
                .and_then(|response| response.error_for_status());
            match response {
                Ok(response) if response.status() == StatusCode::NO_CONTENT => return Ok(None),
                Ok(response) if response.status().is_success() => {
                    match response.json::<RemoteRelease>() {
                        Ok(release) => {
                            remote_release = Some(release);
                            break;
                        }
                        Err(error) => last_error = Some(error.into()),
                    }
                }
                Ok(response) => {
                    last_error = Some(Error::Network(format!(
                        "Unexpected status: {}",
                        response.status()
                    )));
                }
                Err(error) => last_error = Some(error.into()),
            }
        }
        let release = remote_release.ok_or_else(|| last_error.unwrap_or(Error::ReleaseNotFound))?;

        let should_update = match self.version_comparator.as_ref() {
            Some(comparator) => comparator(self.current_version.clone(), release.clone()),
            None => release.version > self.current_version,
        };

        let update = if should_update {
            Some(Update {
                current_version: self.current_version.to_string(),
                config: self.config.clone(),
                target: self.target.clone(),
                extract_path: self.extract_path.clone(),
                version: release.version.to_string(),
                date: release.pub_date,
                download_url: release.download_url(&self.json_target)?.to_owned(),
                body: release.notes.clone(),
                signature: release.signature(&self.json_target)?.to_owned(),
                timeout: self.timeout,
                headers: self.headers.clone(),
                format: release.format(&self.json_target)?,
            })
        } else {
            None
        };

        Ok(update)
    }
}

/// Release metadata and installation options.
#[derive(Debug, Clone)]
pub struct Update {
    /// Config used to check for this update.
    pub config: Config,
    /// Update description
    pub body: Option<String>,
    /// Version used to check for update
    pub current_version: String,
    /// Version announced
    pub version: String,
    /// Update publish date
    pub date: Option<OffsetDateTime>,
    /// Target
    pub target: String,
    /// Extract path
    pub extract_path: PathBuf,
    /// Download URL announced
    pub download_url: Url,
    /// Signature announced
    pub signature: String,
    /// Request timeout
    pub timeout: Option<Duration>,
    /// Request headers
    pub headers: HeaderMap,
    /// Update format
    pub format: UpdateFormat,
}

impl Update {
    /// Downloads the package and verifies its signature.
    ///
    /// Use [`Update::install`] to install it
    pub fn download(&self) -> Result<Vec<u8>> {
        self.download_extended_inner(
            None::<Box<dyn Fn(usize, Option<u64>)>>,
            None::<Box<dyn FnOnce()>>,
        )
    }

    /// Downloads the package and verifies its signature.
    ///
    /// Reports bytes per chunk and the optional total size. The finish callback
    /// runs after the transfer, before signature verification.
    ///
    /// Use [`Update::install`] to install it
    pub fn download_extended<C: Fn(usize, Option<u64>), D: FnOnce()>(
        &self,
        on_chunk: C,
        on_download_finish: D,
    ) -> Result<Vec<u8>> {
        self.download_extended_inner(Some(on_chunk), Some(on_download_finish))
    }

    fn download_extended_inner<C: Fn(usize, Option<u64>), D: FnOnce()>(
        &self,
        on_chunk: Option<C>,
        on_download_finish: Option<D>,
    ) -> Result<Vec<u8>> {
        // set our headers
        let mut headers = self.headers.clone();
        if !headers.contains_key(ACCEPT) {
            headers.insert(ACCEPT, HeaderValue::from_static("application/octet-stream"));
        }
        if !headers.contains_key(USER_AGENT) {
            headers.insert(
                USER_AGENT,
                HeaderValue::from_static("guic-packager-updater"),
            );
        }

        // Reject insecure (non-HTTPS) download URLs unless explicitly allowed (debug build or the
        // `dangerous_insecure_transport_protocol` opt-in).
        let dangerous_insecure = self.config.dangerous_insecure_transport_protocol;
        ensure_secure_url(&self.download_url, dangerous_insecure)?;

        let mut request = http_client(dangerous_insecure)?
            .get(self.download_url.clone())
            .headers(headers);
        if let Some(timeout) = self.timeout {
            request = request.timeout(timeout);
        }

        struct DownloadProgress<R, C: Fn(usize, Option<u64>)> {
            content_length: Option<u64>,
            inner: R,
            on_chunk: Option<C>,
        }

        impl<R: Read, C: Fn(usize, Option<u64>)> Read for DownloadProgress<R, C> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.inner.read(buf).inspect(|&n| {
                    if let Some(on_chunk) = self.on_chunk.as_ref().filter(|_| n != 0) {
                        (on_chunk)(n, self.content_length);
                    }
                })
            }
        }

        let response = request.send()?;

        if !response.status().is_success() {
            return Err(Error::Network(format!(
                "Download request failed with status: {}",
                response.status()
            )));
        }

        let mut source = DownloadProgress {
            content_length: response
                .headers()
                .get("Content-Length")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok()),
            inner: response,
            on_chunk,
        };

        let mut buffer = Vec::new();

        let _ = std::io::copy(&mut source, &mut buffer)?;
        if let Some(on_download_finish) = on_download_finish {
            on_download_finish();
        }

        self.verify_signature(&buffer)?;
        Ok(buffer)
    }

    fn verify_signature(&self, bytes: &[u8]) -> Result<()> {
        let public_key = PublicKey::decode(&base64_to_string(&self.config.pubkey)?)?;
        let signature = Signature::decode(&base64_to_string(&self.signature)?)?;
        public_key.verify(bytes, &signature, true)?;
        Ok(())
    }

    /// Verifies the supplied bytes against this release's signature before installation.
    pub fn install(&self, bytes: Vec<u8>) -> Result<()> {
        self.verify_signature(&bytes)?;
        self.install_verified(bytes)
    }

    fn install_verified(&self, bytes: Vec<u8>) -> Result<()> {
        log::info!("installing update {} ({})", self.version, self.format);
        match self.install_inner(bytes) {
            // On Windows the installer is spawned in a separate process and this process exits, so
            // this success branch is reached on the platforms that install in-process (macOS/Linux).
            Ok(()) => {
                log::info!("update {} installed successfully", self.version);
                Ok(())
            }
            Err(err) => {
                log::error!("failed to install update {}: {err}", self.version);
                Err(err)
            }
        }
    }

    /// Downloads and installs the updater package
    pub fn download_and_install(&self) -> Result<()> {
        let bytes = self.download()?;
        self.install_verified(bytes)
    }

    /// Downloads and installs the updater package
    ///
    /// Reports bytes per chunk and the optional total size. The finish callback
    /// runs after the transfer, before signature verification.
    pub fn download_and_install_extended<C: Fn(usize, Option<u64>), D: FnOnce()>(
        &self,
        on_chunk: C,
        on_download_finish: D,
    ) -> Result<()> {
        let bytes = self.download_extended(on_chunk, on_download_finish)?;
        self.install_verified(bytes)
    }

    // The external installer owns rollback after the application exits.
    #[cfg(windows)]
    fn install_inner(&self, bytes: Vec<u8>) -> Result<()> {
        use std::{io::Write, os::windows::process::CommandExt, process::Command};

        let options = self.config.windows.as_ref();
        let mode = options
            .and_then(|w| w.install_mode.clone())
            .unwrap_or_default();
        let (extension, defaults) = match self.format {
            UpdateFormat::Nsis => (".exe", mode.nsis_args()),
            UpdateFormat::Wix => (".msi", mode.msiexec_args()),
            _ => return Err(Error::UnsupportedUpdateFormat),
        };
        let mut installer = tempfile::Builder::new().suffix(extension).tempfile()?;
        installer.write_all(&bytes)?;
        installer.as_file().sync_all()?;
        let path = installer.into_temp_path();
        let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "SystemRoot is unset")
        })?)
        .join("System32");
        let extra = options
            .and_then(|w| w.installer_args.as_deref())
            .unwrap_or_default();
        let args = defaults
            .iter()
            .copied()
            .chain(extra.iter().map(String::as_str))
            .collect::<Vec<_>>();
        let mut command = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        // Keep paths and arguments out of PowerShell source, including when the
        // user profile contains dollar signs, backticks or parentheses.
        command
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
            ])
            .env("GUIC_INSTALLER", path.as_os_str())
            .env("GUIC_INSTALLER_ARGS", args.join(" "));

        match self.format {
            UpdateFormat::Nsis => {
                command.arg(r#"
                    $options = @{ FilePath = $env:GUIC_INSTALLER; ErrorAction = 'Stop' }
                    if ($env:GUIC_INSTALLER_ARGS) { $options.ArgumentList = $env:GUIC_INSTALLER_ARGS }
                    Start-Process @options
                "#).spawn()?;
            }
            UpdateFormat::Wix => {
                let msiexec = system.join("msiexec.exe");
                let result = command
                    .env("GUIC_MSIEXEC", &msiexec)
                    .env("GUIC_RELAUNCH", current_exe()?)
                    .arg(r#"
                        $arguments = '/i ' + [char]34 + $env:GUIC_INSTALLER + [char]34 + ' ' + $env:GUIC_INSTALLER_ARGS + ' /promptrestart'
                        $process = Start-Process -Wait -PassThru -ErrorAction Stop -FilePath $env:GUIC_MSIEXEC -ArgumentList $arguments
                        if ($process.ExitCode -eq 0) { Start-Process -FilePath $env:GUIC_RELAUNCH }
                    "#)
                    .spawn();
                if result.is_err() {
                    Command::new(msiexec)
                        .arg("/i")
                        .arg(&path)
                        .args(args)
                        .arg("/promptrestart")
                        .spawn()?;
                }
            }
            _ => unreachable!(),
        }
        // Process exit skips destructors. On launch failure TempPath removes the file.
        std::process::exit(0);
    }

    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    fn install_inner(&self, bytes: Vec<u8>) -> Result<()> {
        use std::{fs, io::Write, os::unix::fs::PermissionsExt};

        if !matches!(self.format, UpdateFormat::AppImage) {
            return Err(Error::UnsupportedUpdateFormat);
        }

        let target = &self.extract_path;
        let metadata = fs::symlink_metadata(target)?;
        if !metadata.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "The AppImage target must be a regular file",
            )
            .into());
        }
        let parent = target.parent().ok_or(Error::FailedToDetermineExtractPath)?;
        // Stage on the same filesystem. A failed write or rename leaves the old image intact.
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(&bytes)?;
        staged
            .as_file()
            .set_permissions(fs::Permissions::from_mode(
                metadata.permissions().mode() & 0o777,
            ))?;
        staged.as_file().sync_all()?;
        staged.persist(target)?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn install_inner(&self, bytes: Vec<u8>) -> Result<()> {
        if !matches!(self.format, UpdateFormat::App) {
            return Err(Error::UnsupportedUpdateFormat);
        }
        macos::install(&self.extract_path, bytes)
    }
}

/// Checks for an update using the supplied version and configuration.
pub fn check_update(current_version: Version, config: crate::Config) -> Result<Option<Update>> {
    UpdaterBuilder::new(current_version, config)
        .build()?
        .check()
}

/// Get the updater target for the current platform.
#[doc(hidden)]
pub fn target() -> Option<String> {
    if let (Some(target), Some(arch)) = (get_updater_target(), get_updater_arch()) {
        Some(format!("{target}-{arch}"))
    } else {
        None
    }
}

pub(crate) fn get_updater_target() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some("linux")
    } else if cfg!(target_os = "macos") {
        Some("macos")
    } else if cfg!(target_os = "windows") {
        Some("windows")
    } else {
        None
    }
}

pub(crate) fn get_updater_arch() -> Option<&'static str> {
    if cfg!(target_arch = "x86") {
        Some("i686")
    } else if cfg!(target_arch = "x86_64") {
        Some("x86_64")
    } else if cfg!(target_arch = "arm") {
        Some("armv7")
    } else if cfg!(target_arch = "aarch64") {
        Some("aarch64")
    } else if cfg!(target_arch = "riscv64") {
        Some("riscv64")
    } else {
        None
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn extract_path_from_executable(executable_path: &Path) -> Result<PathBuf> {
    // Return the path of the current executable by default
    // Example C:\Program Files\My App\
    let extract_path = executable_path
        .parent()
        .map(PathBuf::from)
        .ok_or(Error::FailedToDetermineExtractPath)?;

    #[cfg(target_os = "macos")]
    if extract_path.ends_with("Contents/MacOS") {
        return extract_path
            .ancestors()
            .nth(2)
            .map(PathBuf::from)
            .ok_or(Error::FailedToDetermineExtractPath);
    }

    Ok(extract_path)
}

fn base64_to_string(base64_string: &str) -> Result<String> {
    let decoded_string = &base64::engine::general_purpose::STANDARD.decode(base64_string)?;
    let result = std::str::from_utf8(decoded_string)
        .map_err(|_| Error::SignatureUtf8(base64_string.into()))?
        .to_string();
    Ok(result)
}

/// Build a blocking HTTP client that refuses to follow redirects which downgrade the transport
/// security or exceed a small redirect budget.
///
/// Cross-host HTTPS redirects (e.g. GitHub release downloads served from a different host) are
/// allowed. HTTPS requests may never redirect to HTTP.
fn http_client(allow_insecure: bool) -> Result<Client> {
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > 5 {
            return attempt.error("too many redirects while retrieving update");
        }
        if redirect_allowed(attempt.previous(), attempt.url(), allow_insecure) {
            attempt.follow()
        } else {
            attempt.error(
                "refusing to follow an insecure redirect to a non-HTTPS URL while retrieving update",
            )
        }
    });

    Client::builder()
        .redirect(policy)
        .build()
        .map_err(Into::into)
}

fn redirect_allowed(previous: &[Url], next: &Url, allow_insecure: bool) -> bool {
    if next.scheme() != "https" && previous.last().is_some_and(|url| url.scheme() == "https") {
        return false;
    }
    ensure_secure_url(next, allow_insecure).is_ok()
}

/// Reject a URL that is not served over a secure transport, unless insecure transport is allowed
/// (debug build or the `dangerous_insecure_transport_protocol` opt-in). Warns when an insecure URL
/// is only tolerated because this is a debug build.
fn ensure_secure_url(url: &Url, allow_insecure: bool) -> Result<()> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::InsecureTransport(url.clone()));
    }
    if !allow_insecure && url.scheme() != "https" {
        #[cfg(debug_assertions)]
        log::warn!(
                "Using HTTP for a debug build. \
                 Release builds will reject it unless `dangerous_insecure_transport_protocol` is enabled."
            );
        #[cfg(not(debug_assertions))]
        return Err(Error::InsecureTransport(url.clone()));
    }

    Ok(())
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn insecure_opt_in_never_allows_a_downgrade() {
        let http = Url::parse("http://localhost/feed").unwrap();
        let https = Url::parse("https://example.org/app").unwrap();
        let local = Url::parse("file:///app").unwrap();
        assert!(redirect_allowed(std::slice::from_ref(&http), &https, false));
        assert!(redirect_allowed(std::slice::from_ref(&http), &http, true));
        assert!(!redirect_allowed(std::slice::from_ref(&https), &http, true));
        assert!(!redirect_allowed(&[http], &local, true));
    }
}
