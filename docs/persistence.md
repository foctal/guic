# Application Persistence

`guic_core::JsonStore` stores settings, recent files, workspace metadata, and
per-window state as human-readable JSON.

```rust
use guic::prelude::{JsonStore, LoadSource};
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize, Serialize)]
struct Settings {
    theme: String,
}

fn load_settings() -> Result<Settings, guic::core::PersistenceError> {
    let store = JsonStore::new("state/settings.json");
    let Some(recovered) = store.load_recovering::<Settings>()? else {
        return Ok(Settings::default());
    };
    if recovered.source == LoadSource::Backup {
        eprintln!("Recovered settings from the previous save");
    }
    Ok(recovered.value)
}
```

Call `store.save(&settings)?` to write a new generation. The destination must
be absent or a regular file. Each save synchronizes a temporary file in the
same directory, rotates the primary file to `.bak`, then replaces the primary.
On Unix, new files are private to the owner and directory synchronization is
best effort.

Use one writer per store. Keep secrets in the operating system's credential vault.
