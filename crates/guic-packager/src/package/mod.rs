// Copyright 2023-2023 CrabNebula Ltd.
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use crate::{config, shell::CommandExt, util, Config, PackageFormat};

use self::context::Context;

mod app;
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
mod appimage;
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
mod deb;
#[cfg(target_os = "macos")]
mod dmg;
mod nsis;
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
mod pacman;
#[cfg(windows)]
mod wix;

mod context;

/// Generated Package metadata.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PackageOutput {
    /// The package type.
    pub format: PackageFormat,
    /// All paths for this package.
    pub paths: Vec<PathBuf>,
}

impl PackageOutput {
    /// Creates a new package output.
    ///
    /// This is only useful if you need to sign the packages in a different process,
    /// after packaging the app and storing its paths.
    pub fn new(format: PackageFormat, paths: Vec<PathBuf>) -> Self {
        Self { format, paths }
    }
}

/// Package an app using the specified config.
#[tracing::instrument(level = "trace", skip(config))]
pub fn package(config: &Config) -> crate::Result<Vec<PackageOutput>> {
    let mut formats = config
        .formats
        .clone()
        .unwrap_or_else(|| PackageFormat::platform_default().to_vec());

    if formats.is_empty() {
        return Ok(Vec::new());
    }

    if formats.contains(&PackageFormat::Default) {
        formats = PackageFormat::platform_default().to_vec();
    }

    if formats.contains(&PackageFormat::All) {
        formats = PackageFormat::platform_all().to_vec();
    }

    formats.sort_by_key(|f| f.priority());

    let formats_comma_separated = formats
        .iter()
        .map(|f| f.short_name())
        .collect::<Vec<_>>()
        .join(",");

    run_hook(config, &formats_comma_separated, None)?;

    let ctx = Context::new(config)?;

    let mut packages = Vec::new();
    for format in &formats {
        run_hook(config, &formats_comma_separated, Some(format.short_name()))?;

        let paths = match format {
            PackageFormat::App => app::package(&ctx),
            #[cfg(target_os = "macos")]
            PackageFormat::Dmg => {
                // PackageFormat::App is required for the DMG bundle
                if !packages
                    .iter()
                    .any(|b: &PackageOutput| b.format == PackageFormat::App)
                {
                    let paths = app::package(&ctx)?;
                    packages.push(PackageOutput {
                        format: PackageFormat::App,
                        paths,
                    });
                }
                dmg::package(&ctx)
            }
            #[cfg(target_os = "windows")]
            PackageFormat::Wix => wix::package(&ctx),
            PackageFormat::Nsis => nsis::package(&ctx),
            #[cfg(any(
                target_os = "linux",
                target_os = "dragonfly",
                target_os = "freebsd",
                target_os = "netbsd",
                target_os = "openbsd"
            ))]
            PackageFormat::Deb => deb::package(&ctx),
            #[cfg(any(
                target_os = "linux",
                target_os = "dragonfly",
                target_os = "freebsd",
                target_os = "netbsd",
                target_os = "openbsd"
            ))]
            PackageFormat::AppImage => appimage::package(&ctx),
            #[cfg(any(
                target_os = "linux",
                target_os = "dragonfly",
                target_os = "freebsd",
                target_os = "netbsd",
                target_os = "openbsd"
            ))]
            PackageFormat::Pacman => pacman::package(&ctx),

            _ => {
                tracing::warn!("ignoring {}", format.short_name());
                continue;
            }
        }?;

        packages.push(PackageOutput {
            format: *format,
            paths,
        });
    }

    #[cfg(target_os = "macos")]
    {
        // Clean up .app if only building dmg
        if !formats.contains(&PackageFormat::App) {
            if let Some(app_bundle_paths) = packages
                .iter()
                .position(|b| b.format == PackageFormat::App)
                .map(|i| packages.remove(i))
                .map(|b| b.paths)
            {
                for p in &app_bundle_paths {
                    use crate::Error;
                    use std::fs;

                    tracing::debug!("Cleaning {}", p.display());
                    match p.is_dir() {
                        true => {
                            fs::remove_dir_all(p).map_err(|e| Error::IoWithPath(p.clone(), e))?
                        }
                        false => fs::remove_file(p).map_err(|e| Error::IoWithPath(p.clone(), e))?,
                    };
                }
            }
        }
    }

    Ok(packages)
}

fn run_hook(config: &Config, formats: &str, format: Option<&str>) -> crate::Result<()> {
    let (name, hook) = match format {
        Some(_) => (
            "beforeEachPackageCommand",
            &config.before_each_package_command,
        ),
        None => ("beforePackagingCommand", &config.before_packaging_command),
    };
    let Some(hook) = hook else { return Ok(()) };
    let (script, dir) = match hook {
        config::HookCommand::Script(script) => (script, None),
        config::HookCommand::ScriptWithOptions { script, dir } => (script, dir.as_ref()),
    };
    let mut command = util::cross_command(script);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    if let Some(format) = format {
        command.env("CARGO_PACKAGER_FORMAT", format);
    }
    // Hook source may include credentials. Report only its name and output.
    tracing::info!(?format, "Running {name}");
    command
        .env("CARGO_PACKAGER_FORMATS", formats)
        .output_ok_info()
        .map_err(|error| {
            crate::Error::HookCommandFailure(name.into(), "<redacted>".into(), error)
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_errors_identify_the_hook_without_logging_its_source() {
        let hook = config::HookCommand::Script("exit 17".into());
        let mut config = Config::default();
        config.before_packaging_command = Some(hook.clone());
        config.before_each_package_command = Some(hook);
        for (format, name) in [
            (None, "beforePackagingCommand"),
            (Some("app"), "beforeEachPackageCommand"),
        ] {
            let error = run_hook(&config, "app", format).unwrap_err().to_string();
            assert!(error.contains(name));
            assert!(!error.contains("exit 17"));
        }
    }
}
