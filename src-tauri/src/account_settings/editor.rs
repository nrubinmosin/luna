//! The native window's editor for an account's own settings file.

use super::*;
use crate::boundary::SETTINGS_MAX;
use crate::held::Dir;
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};

mod hooks;
pub(crate) mod paste;
pub(crate) use hooks::own as hook_files;
pub(crate) use hooks::{account_hook_effects, account_hooks, change_account_hook};

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    Json,
    Toml,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigFile {
    text: String,
    revision: Option<String>,
    format: Format,
    will_overwrite_on_sync: bool,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum ConfigWrite {
    Saved { revision: String, will_overwrite_on_sync: bool, durability_error: Option<String> },
    Conflict { revision: Option<String> },
    Invalid { problem: ConfigProblem },
    CommentLoss { key: luna_window::settings_paste::Key },
}

struct Target {
    dir: Dir,
    file: String,
    path: PathBuf,
}

impl Target {
    fn open(root: &Path, provider: Provider, name: &str, account_id: &str) -> Result<Self, String> {
        crate::accounts::validate_name(name)?;
        let account = root.join(provider.accounts_dir()).join(name);
        let account_path = account.to_str().ok_or("Account path is not UTF-8")?;
        let dir = crate::accounts::held_local_account(root, &account)?;
        if dir.id().map_err(|e| format!("{}: {e}", account.display()))? != account_id {
            return Err("The account folder has changed. Open the account again.".into());
        }
        let path = config_file(provider, account_path)?;
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        Ok(Self { dir, file, path })
    }

    /// Another settings file of the same held folder.
    fn beside(self, file: &str) -> Self {
        Self { path: self.path.with_file_name(file), file: file.into(), dir: self.dir }
    }

    fn error(&self, err: std::io::Error) -> String {
        format!("{}: {err}", self.path.display())
    }

    #[cfg(test)]
    fn hold(&self) -> Result<crate::account_use::Held, String> {
        let account = self.path.parent().expect("settings have an account").to_string_lossy().into_owned();
        crate::account_use::hold(&[account])
    }

    fn open_file(&self) -> Result<Option<std::fs::File>, String> {
        self.open_file_io().map_err(|e| self.error(e))
    }

    fn open_file_io(&self) -> std::io::Result<Option<std::fs::File>> {
        let file = self.dir.open_file(&self.file).map_err(|e| {
            if e.kind() == ErrorKind::InvalidInput {
                std::io::Error::new(e.kind(), "This is a link or is not a regular settings file. Edit a linked file where it points.")
            } else {
                e
            }
        })?;
        if let Some(file) = &file {
            if !Dir::single_link(file)? {
                return Err(std::io::Error::new(ErrorKind::InvalidInput, "The settings file has more than one hard link"));
            }
        }
        Ok(file)
    }

    fn read(&self) -> Result<Option<Snapshot>, String> {
        self.read_io().map_err(|e| self.error(e))
    }

    fn read_io(&self) -> std::io::Result<Option<Snapshot>> {
        let Some(file) = self.open_file_io()? else { return Ok(None) };
        let access = access(&file)?;
        let mut bytes = Vec::new();
        (&file).take(SETTINGS_MAX + 1).read_to_end(&mut bytes)?;
        limit(bytes.len()).map_err(std::io::Error::other)?;
        let revision = revision(&bytes, &file, &access)?;
        Ok(Some(Snapshot {
            bytes,
            revision,
            access,
            #[cfg(windows)]
            file,
        }))
    }

    /// The caller holds the shared settings lock from before the first read.
    fn save(&self, text: &str, expected: Option<&str>, will_overwrite_on_sync: bool) -> Result<ConfigWrite, String> {
        self.save_seeing(text, expected, will_overwrite_on_sync, |_| {})
    }

    fn save_seeing(
        &self,
        text: &str,
        expected: Option<&str>,
        will_overwrite_on_sync: bool,
        before_recheck: impl FnOnce(&str),
    ) -> Result<ConfigWrite, String> {
        self.save_with(text, expected, will_overwrite_on_sync, before_recheck, sync_replacement)
    }

    fn save_with(
        &self,
        text: &str,
        expected: Option<&str>,
        will_overwrite_on_sync: bool,
        before_recheck: impl FnOnce(&str),
        sync_after: impl FnOnce(&Dir, &Dir) -> std::io::Result<()>,
    ) -> Result<ConfigWrite, String> {
        // Sweep only names this editor generates. Cleanup is best effort.
        let _ = self.dir.sweep_temps(&self.file);
        #[cfg(unix)]
        let stage = self.dir.save_stage(false).ok().flatten();
        #[cfg(unix)]
        if let Some(stage) = &stage {
            let _ = stage.sweep_temps(&self.file);
        }
        let first = match self.read_io() {
            Err(e) if expected.is_some() && e.kind() == ErrorKind::PermissionDenied => return Ok(ConfigWrite::Conflict { revision: None }),
            result => result.map_err(|e| self.error(e))?,
        };
        let seen = first.as_ref().map(|s| s.revision.as_str());
        if seen != expected {
            return Ok(ConfigWrite::Conflict { revision: seen.map(str::to_owned) });
        }
        if let Some(first) = &first {
            if first.bytes == text.as_bytes() {
                return Ok(ConfigWrite::Saved { revision: first.revision.clone(), will_overwrite_on_sync, durability_error: None });
            }
        }

        let temp = format!("{}.{}.luna-tmp", self.file, crate::secret::random_hex(8));
        #[cfg(unix)]
        let stage = match stage {
            Some(stage) => stage,
            None => self.dir.save_stage(true).map_err(|e| self.error(e))?.expect("make opens the staging directory"),
        };
        #[cfg(unix)]
        let stage = &stage;
        #[cfg(not(unix))]
        let stage = &self.dir;
        #[cfg(windows)]
        let copy_dacl = first.as_ref().and_then(|s| s.access.dacl.as_deref()).is_some_and(|s| !crate::secret::sddl_inherits_only(s));
        #[cfg(windows)]
        let mut file =
            if copy_dacl { stage.create_account_temp(&temp) } else { stage.create_new(&temp, false) }.map_err(|e| self.error(e))?;
        #[cfg(not(windows))]
        let mut file = stage.create_new(&temp, true).map_err(|e| self.error(e))?;
        let mut replaced = false;
        let result = (|| {
            #[cfg(windows)]
            if let Some(first) = &first {
                if copy_dacl {
                    crate::secret::acl::copy_dacl(&first.file, &file).map_err(|e| self.error(e))?;
                } else if crate::secret::acl::file_dacl(&file).map_err(|e| self.error(e))? != first.access.dacl {
                    return Err("The replacement would inherit different access permissions".into());
                }
            }
            #[cfg(unix)]
            preserve_unix(&file, first.as_ref().map(|s| &s.access)).map_err(|e| self.error(e))?;
            drop(first);
            file.write_all(text.as_bytes()).map_err(|e| self.error(e))?;
            file.sync_all().map_err(|e| self.error(e))?;
            before_recheck(&temp);
            // External editors and the CLIs do not take Luna's lock.
            let last = match self.read_io() {
                Err(e) if e.kind() == ErrorKind::PermissionDenied => return Ok(ConfigWrite::Conflict { revision: None }),
                result => result.map_err(|e| self.error(e))?,
            };
            let seen = last.as_ref().map(|s| s.revision.as_str());
            if seen != expected {
                return Ok(ConfigWrite::Conflict { revision: seen.map(str::to_owned) });
            }
            let replace = seen.is_some();
            drop(last);
            #[cfg(unix)]
            let installed = self.dir.install_from(stage, &file, &temp, &self.file, replace);
            #[cfg(not(unix))]
            let installed = stage.rename(&self.dir, &file, &temp, &self.file, replace);
            match installed {
                Ok(()) => {
                    replaced = true;
                    let durability_error =
                        sync_after(&self.dir, stage).err().map(|e| format!("The file was saved, but syncing its directories failed: {e}"));
                    let revision = access(&file)
                        .and_then(|access| revision(text.as_bytes(), &file, &access))
                        .map_err(|e| format!("The file was saved, but its revision could not be read: {e}. Reload the editor."))?;
                    Ok(ConfigWrite::Saved { revision, will_overwrite_on_sync, durability_error })
                }
                Err(e) if !replace && e.kind() == ErrorKind::AlreadyExists => {
                    Ok(ConfigWrite::Conflict { revision: self.read()?.map(|s| s.revision) })
                }
                Err(e) => Err(self.error(e)),
            }
        })();
        if !replaced {
            #[cfg(unix)]
            stage.remove_staged(&file, &temp);
            #[cfg(not(unix))]
            stage.remove_file(&file, &temp);
        }
        result
    }
}

#[cfg(unix)]
fn sync_replacement(dir: &Dir, stage: &Dir) -> std::io::Result<()> {
    let dest = dir.sync();
    let source = stage.sync();
    dest.and(source)
}

#[cfg(not(unix))]
fn sync_replacement(_: &Dir, _: &Dir) -> std::io::Result<()> {
    Ok(())
}

struct Snapshot {
    bytes: Vec<u8>,
    revision: String,
    access: Access,
    #[cfg(windows)]
    file: std::fs::File,
}

fn revision(bytes: &[u8], file: &std::fs::File, access: &Access) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    hash.update(Sha256::digest(bytes));
    hash.update(Dir::file_id(file)?);
    access.hash_into(&mut hash);
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(unix)]
struct Access {
    uid: u32,
    gid: u32,
    mode: u32,
    acl: bool,
    changed: (i64, i64),
}

#[cfg(unix)]
impl Access {
    fn hash_into(&self, hash: &mut Sha256) {
        hash.update(self.uid.to_le_bytes());
        hash.update(self.gid.to_le_bytes());
        hash.update(self.mode.to_le_bytes());
        hash.update([u8::from(self.acl)]);
        hash.update(self.changed.0.to_le_bytes());
        hash.update(self.changed.1.to_le_bytes());
    }
}

#[cfg(unix)]
fn access(file: &std::fs::File) -> std::io::Result<Access> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok(Access {
        uid: m.uid(),
        gid: m.gid(),
        mode: m.mode() & 0o7777,
        acl: crate::secret::has_unix_acl(file)?,
        changed: (m.ctime(), m.ctime_nsec()),
    })
}

#[cfg(unix)]
fn preserve_unix(file: &std::fs::File, source: Option<&Access>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let Some(source) = source else { return Ok(()) };
    let target = access(file)?;
    if source.acl || target.acl {
        return Err(std::io::Error::other("Cannot preserve the settings file's extended ACL. Edit it in place with an external editor."));
    }
    if (source.uid, source.gid) != (target.uid, target.gid) || source.mode & 0o7000 != 0 {
        return Err(std::io::Error::other("Cannot preserve the settings file's owner, group, or special permission bits."));
    }
    file.set_permissions(std::fs::Permissions::from_mode(source.mode))
}

#[cfg(windows)]
struct Access {
    dacl: Option<String>,
    owner: Option<String>,
    attributes: u32,
}

#[cfg(windows)]
impl Access {
    fn hash_into(&self, hash: &mut Sha256) {
        hash.update(self.attributes.to_le_bytes());
        hash.update(self.owner.as_deref().unwrap_or(""));
        hash.update([0]);
        hash.update(self.dacl.as_deref().unwrap_or(""));
    }
}

#[cfg(windows)]
fn access(file: &std::fs::File) -> std::io::Result<Access> {
    use std::os::windows::fs::MetadataExt;
    let dacl = crate::secret::acl::file_dacl(file)?;
    let owner = dacl.as_ref().map(|_| crate::secret::acl::owner_sid_by_handle(file)).transpose()?;
    Ok(Access { dacl, owner, attributes: file.metadata()?.file_attributes() })
}

fn limit(len: usize) -> Result<(), String> {
    if len as u64 > SETTINGS_MAX {
        return Err(format!("The settings file is larger than {} MiB", SETTINGS_MAX >> 20));
    }
    Ok(())
}

#[cfg(not(any(windows, unix)))]
struct Access;

#[cfg(not(any(windows, unix)))]
impl Access {
    fn hash_into(&self, _: &mut Sha256) {}
}

#[cfg(not(any(windows, unix)))]
fn access(_: &std::fs::File) -> std::io::Result<Access> {
    Err(std::io::Error::other("Account settings are unsupported on this platform"))
}

/// Whether a settings file has more brackets and separators than are parsed to
/// tell something of it: one that is all brackets makes many times its text.
fn crowded(provider: Provider, text: &str) -> bool {
    const PARTS: usize = 100_000;
    let parts: &[u8] = match provider {
        Provider::Claude => b"{[,",
        Provider::Codex => b"{[,=.",
    };
    text.bytes().filter(|b| parts.contains(b)).count() > PARTS
}

/// Whether the next sync puts the parent's settings over this account's, as
/// they are or as they will be once changed. Of a file too crowded to parse
/// for this, that it may.
fn sync_child(root: &Path, provider: Provider, name: &str, state: &SyncState, child: Option<&[u8]>) -> bool {
    let parent = match provider {
        Provider::Claude => &state.claude,
        Provider::Codex => &state.codex,
    };
    let Some(parent) = parent.as_deref().filter(|parent| *parent != name) else { return false };
    let candidate = || -> Result<(), String> {
        crate::accounts::validate_name(parent)?;
        let parent = root.join(provider.accounts_dir()).join(parent);
        let dir = crate::accounts::held_local_account(root, &parent)?;
        let path = config_file(provider, &parent.to_string_lossy())?;
        let file =
            dir.open_file(path.file_name().unwrap().to_str().unwrap()).map_err(|e| e.to_string())?.ok_or("Parent settings are missing")?;
        if !Dir::single_link(&file).map_err(|e| e.to_string())? {
            return Err("Parent settings have more than one hard link".into());
        }
        let mut bytes = Vec::new();
        file.take(SETTINGS_MAX + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        limit(bytes.len())?;
        let parent = std::str::from_utf8(&bytes).map_err(|_| "Parent settings are not UTF-8")?;
        if crowded(provider, parent) {
            return Ok(());
        }
        check_config(provider, parent)?;
        match provider {
            Provider::Claude => Ok(()),
            Provider::Codex => {
                let child = std::str::from_utf8(child.unwrap_or_default()).map_err(|_| "Child settings are not UTF-8")?;
                if crowded(provider, child) {
                    return Ok(());
                }
                let doc = child.parse::<DocumentMut>().map_err(|_| "Child settings are invalid TOML")?;
                codex_copy(parent, &doc).map(drop)
            }
        }
    };
    candidate().is_ok()
}

pub(crate) fn edit_account_identity(provider: Provider, name: String) -> Result<crate::accounts::AccountIdentity, String> {
    crate::accounts::validate_name(&name)?;
    let root = crate::accounts::accounts_root()?;
    let dir = root.join(provider.accounts_dir()).join(name);
    let held = crate::accounts::held_local_account(&root, &dir)?;
    let id = held.id().map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(crate::accounts::AccountIdentity { path: dir.to_string_lossy().into_owned(), id })
}

pub(crate) fn read_account_config(provider: Provider, name: String, account_id: String) -> Result<ConfigFile, String> {
    let root = crate::accounts::accounts_root()?;
    let target = Target::open(&root, provider, &name, &account_id)?;
    let snapshot = target.read()?;
    let warning = sync_child(&root, provider, &name, &settings_sync_state(), snapshot.as_ref().map(|s| s.bytes.as_slice()));
    config_read(&target, provider, warning, snapshot)
}

#[cfg(test)]
fn read_config(target: &Target, provider: Provider, will_overwrite_on_sync: bool) -> Result<ConfigFile, String> {
    config_read(target, provider, will_overwrite_on_sync, target.read()?)
}

fn config_read(
    target: &Target,
    provider: Provider,
    will_overwrite_on_sync: bool,
    snapshot: Option<Snapshot>,
) -> Result<ConfigFile, String> {
    let (format, empty) = match provider {
        Provider::Claude => (Format::Json, "{}\n"),
        Provider::Codex => (Format::Toml, ""),
    };
    let (text, revision) = match snapshot {
        Some(s) => (String::from_utf8(s.bytes).map_err(|_| format!("{} is not UTF-8 text", target.path.display()))?, Some(s.revision)),
        None => (empty.into(), None),
    };
    Ok(ConfigFile { text, revision, format, will_overwrite_on_sync })
}

pub(crate) fn check_account_config(
    provider: Provider,
    name: String,
    account_id: String,
    text: String,
) -> Result<Option<ConfigProblem>, String> {
    limit(text.len())?;
    drop(Target::open(&crate::accounts::accounts_root()?, provider, &name, &account_id)?.open_file()?);
    Ok(parse_config(provider, &text).err())
}

pub(crate) fn format_account_config(provider: Provider, name: String, account_id: String, text: String) -> Result<String, String> {
    limit(text.len())?;
    drop(Target::open(&crate::accounts::accounts_root()?, provider, &name, &account_id)?.open_file()?);
    let formatted = format_config(provider, &text)?;
    limit(formatted.len())?;
    Ok(formatted)
}

pub(crate) fn write_account_config_checked(
    provider: Provider,
    name: String,
    account_id: String,
    encoded: String,
    revision: Option<String>,
    force: bool,
) -> Result<ConfigWrite, String> {
    use base64::Engine;
    if encoded.len() > (SETTINGS_MAX as usize).div_ceil(3) * 4 {
        return Err("The settings file is larger than 4 MiB".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|_| "Invalid settings payload")?;
    let text = String::from_utf8(bytes).map_err(|_| "Settings payload is not UTF-8")?;
    limit(text.len())?;
    with_config_writer(provider, &name, &account_id, true, |target, root| {
        let warning = sync_child(root, provider, &name, &settings_sync_state(), Some(text.as_bytes()));
        write_config(&target, provider, &text, revision.as_deref(), force, warning)
    })
}

fn with_config_writer<T>(
    provider: Provider,
    name: &str,
    account_id: &str,
    require_idle: bool,
    write: impl FnOnce(Target, &Path) -> Result<T, String>,
) -> Result<T, String> {
    crate::accounts::validate_name(name)?;
    let root = crate::accounts::accounts_root()?;
    // Take the CLI hold before the settings lock, then start the held
    // filesystem walk under the lock shared with root changes.
    let account = root.join(provider.accounts_dir()).join(name).to_string_lossy().into_owned();
    #[cfg(target_os = "linux")]
    if crate::background::blocks_guest_account(&account) {
        return Err("A previous helper exit is unconfirmed".into());
    }
    let _account = if require_idle { Some(crate::account_use::hold(&[account])?) } else { None };
    let _editing = editing()?;
    if crate::accounts::accounts_root()? != root {
        return Err("The accounts root changed. Open the account again.".into());
    }
    let target = Target::open(&root, provider, name, account_id)?;
    write(target, &root)
}

fn write_config(
    target: &Target,
    provider: Provider,
    text: &str,
    revision: Option<&str>,
    force: bool,
    will_overwrite_on_sync: bool,
) -> Result<ConfigWrite, String> {
    if let Some(problem) = (!force).then(|| parse_config(provider, text).err()).flatten() {
        return Ok(ConfigWrite::Invalid { problem });
    }
    target.save(text, revision, will_overwrite_on_sync)
}

fn format_config(provider: Provider, text: &str) -> Result<String, String> {
    let mut output = SettingsOutput(Vec::new());
    match parse_config(provider, text).map_err(|e| e.to_string())? {
        Parsed::Json => format_json(text, &mut output).map_err(|e| e.to_string())?,
        Parsed::Toml(mut doc) => {
            use toml_edit::visit_mut::VisitMut;
            let mut spacing = TomlSpacing::default();
            spacing.visit_document_mut(&mut doc);
            if spacing.dotted {
                return Err("Format would reorder dotted TOML keys. Edit their spacing by hand.".into());
            }
            write!(output, "{doc}").map_err(|e| e.to_string())?;
        }
    }
    String::from_utf8(output.0).map_err(|e| e.to_string())
}

struct SettingsOutput(Vec<u8>);

impl Write for SettingsOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        limit(self.0.len().saturating_add(bytes.len())).map_err(std::io::Error::other)?;
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Two-space JSON layout over validated tokens. Keys, literals and repeated
/// members are copied from the original text so formatting cannot round a
/// number, normalize a string escape or drop a member.
fn format_json(text: &str, out: &mut impl Write) -> std::io::Result<()> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut depth = 0;
    let mut previous = 0;
    fn indent(out: &mut impl Write, depth: usize) -> std::io::Result<()> {
        out.write_all(b"\n")?;
        for _ in 0..depth {
            out.write_all(b"  ")?;
        }
        Ok(())
    }
    fn delimiter(byte: u8) -> bool {
        byte.is_ascii_whitespace() || b"{}[],:".contains(&byte)
    }
    while let Some(&byte) = bytes.get(i) {
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        match byte {
            b'}' | b']' => {
                depth -= 1;
                if !matches!(previous, b'{' | b'[') {
                    indent(out, depth)?;
                }
            }
            b':' | b',' => {}
            _ => {
                if matches!(previous, b'{' | b'[' | b',') {
                    indent(out, depth)?;
                }
                match byte {
                    b'{' | b'[' => depth += 1,
                    b'"' => loop {
                        let inside = bytes[i];
                        i += 1;
                        match inside {
                            b'"' => break,
                            b'\\' => i += 1,
                            _ => {}
                        }
                    },
                    _ => {
                        while bytes.get(i).is_some_and(|&b| !delimiter(b)) {
                            i += 1;
                        }
                    }
                }
            }
        }
        out.write_all(&bytes[start..i])?;
        if byte == b':' {
            out.write_all(b" ")?;
        }
        previous = byte;
    }
    out.write_all(b"\n")
}

// Keep comments, line breaks and literal spelling in toml_edit's decor and
// representations. Its fmt() methods clear decor, including comments.
#[derive(Default)]
struct TomlSpacing {
    dotted: bool,
}

impl toml_edit::visit_mut::VisitMut for TomlSpacing {
    fn visit_table_like_mut(&mut self, table: &mut dyn toml_edit::TableLike) {
        self.dotted |= table.is_dotted();
        toml_edit::visit_mut::visit_table_like_mut(self, table);
    }
    fn visit_table_like_kv_mut(&mut self, mut key: toml_edit::KeyMut<'_>, item: &mut toml_edit::Item) {
        if let Some(value) = item.as_value_mut() {
            let key = key.leaf_decor_mut();
            if horizontal(key.suffix()) {
                key.set_suffix(" ");
            }
            let value = value.decor_mut();
            if horizontal(value.prefix()) {
                value.set_prefix(" ");
            }
        }
        toml_edit::visit_mut::visit_item_mut(self, item);
    }

    fn visit_array_mut(&mut self, array: &mut toml_edit::Array) {
        for (index, value) in array.iter_mut().enumerate() {
            let decor = value.decor_mut();
            if horizontal(decor.prefix()) {
                decor.set_prefix(if index == 0 { "" } else { " " });
            }
            if horizontal(decor.suffix()) {
                decor.set_suffix("");
            }
        }
        if horizontal(Some(array.trailing())) {
            array.set_trailing("");
        }
        toml_edit::visit_mut::visit_array_mut(self, array);
    }
}

fn horizontal(raw: Option<&toml_edit::RawString>) -> bool {
    raw.and_then(toml_edit::RawString::as_str).is_none_or(|s| s.bytes().all(|b| matches!(b, b' ' | b'\t')))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn account(root: &Path, provider: Provider, name: &str) -> (PathBuf, String) {
        let path = root.join(provider.accounts_dir()).join(name);
        fs::create_dir_all(&path).unwrap();
        let id = crate::accounts::held_local_account(root, &path).unwrap().id().unwrap();
        (path, id)
    }

    #[test]
    fn account_editor_reads_and_writes_crlf_bytes() {
        let root = dir("editor-crlf");
        let (path, id) = account(&root, Provider::Claude, "work");
        let file = path.join("settings.json");
        let before = "{\r\n}\r\n";
        fs::write(&file, before).unwrap();
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        let opened = read_config(&target, Provider::Claude, false).unwrap();
        assert_eq!(opened.text, before);
        let after = "{\r\n  \"model\": \"opus\"\r\n}\r\n";
        assert!(matches!(
            write_config(&target, Provider::Claude, after, opened.revision.as_deref(), false, false).unwrap(),
            ConfigWrite::Saved { .. }
        ));
        assert_eq!(fs::read(&file).unwrap(), after.as_bytes());
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn both_editors_create_and_round_trip_and_require_force_for_invalid_text() {
        let root = dir("editor-round-trip");
        for (provider, filename, kind, empty, text, bad) in [
            (Provider::Claude, "settings.json", "json", "{}\n", "{\"model\":\"opus\"}\n", "{\n  \"model\": ,\n}"),
            (Provider::Codex, "config.toml", "toml", "", "model = \"gpt\"\n", "model = \"gpt\"\ninvalid = ["),
        ] {
            let (path, id) = account(&root, provider, "work");
            let target = Target::open(&root, provider, "work", &id).unwrap();
            let file = read_config(&target, provider, true).unwrap();
            assert_eq!(
                serde_json::to_value(&file).unwrap(),
                json!({
                    "format": kind, "text": empty, "revision": null, "willOverwriteOnSync": true
                })
            );
            let write = |text, revision, force| write_config(&target, provider, text, revision, force, true).unwrap();
            assert!(matches!(
                write(&file.text, None, false),
                ConfigWrite::Saved { will_overwrite_on_sync: true, durability_error: None, .. }
            ));
            let settings = path.join(filename);
            assert_eq!(fs::read_to_string(&settings).unwrap(), empty);
            #[cfg(windows)]
            let dacl = {
                fs::remove_file(&settings).unwrap();
                crate::secret::create_private(&settings).unwrap().write_all(empty.as_bytes()).unwrap();
                protected_dacl(&settings)
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&settings, fs::Permissions::from_mode(0o640)).unwrap();
            }
            let file = read_config(&target, provider, false).unwrap();
            let ConfigWrite::Saved { revision, .. } = write(text, file.revision.as_deref(), false) else {
                panic!("could not save the edited settings");
            };
            #[cfg(windows)]
            assert_eq!(protected_dacl(&settings), dacl);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(&settings).unwrap().permissions().mode() & 0o777, 0o640);
            }
            let file = read_config(&target, provider, false).unwrap();
            assert_eq!((file.text.as_str(), file.revision.as_deref()), (text, Some(revision.as_str())));
            let ConfigWrite::Invalid { problem } = write(bad, Some(&revision), false) else {
                panic!("invalid settings were accepted");
            };
            assert_eq!(problem.line, 2);
            assert!(problem.column > 1);
            assert_eq!(fs::read_to_string(&settings).unwrap(), text);
            assert!(matches!(write(bad, Some(&revision), true), ConfigWrite::Saved { .. }));
            assert_eq!(read_config(&target, provider, false).unwrap().text, bad);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    fn protected_dacl(path: &Path) -> String {
        let dacl = crate::secret::acl::dacl_sddl(path).unwrap();
        let entries = dacl.strip_prefix("D:P").expect("the DACL is protected");
        // Windows marks a DACL applied through SetSecurityInfo as converted
        // to automatic inheritance (AI), even when it stays protected.
        entries.strip_prefix("AI").unwrap_or(entries).to_owned()
    }

    #[test]
    fn a_stale_editor_cannot_replace_a_sync_even_with_force() {
        let root = dir("editor-sync");
        let (parent, _) = account(&root, Provider::Claude, "parent");
        let (child, id) = account(&root, Provider::Claude, "child");
        let state = SyncState { claude: Some("parent".into()), codex: None, on_start: false };
        assert!(!sync_child(&root, Provider::Claude, "child", &state, None));
        let target = Target::open(&root, Provider::Claude, "child", &id).unwrap();
        let opened = read_config(&target, Provider::Claude, true).unwrap();
        fs::write(parent.join("settings.json"), r#"{"parent":true}"#).unwrap();
        assert!(sync_child(&root, Provider::Claude, "child", &state, None));
        assert!(sync_child(&root, Provider::Claude, "child", &state, Some(b"{")));
        // A child that is the same as its parent is still one: what is saved next goes.
        assert!(sync_child(&root, Provider::Claude, "child", &state, Some(br#"{"parent":true}"#)));
        assert!(!sync_child(&root, Provider::Claude, "parent", &state, None));
        assert!(!sync_child(&root, Provider::Codex, "child", &state, None));
        LOCK_AT.with(|lock| *lock.borrow_mut() = Some(root.join("settings.lock")));
        sync_one(Provider::Claude, &parent.to_string_lossy(), &child.to_string_lossy()).unwrap();
        {
            let _editing = editing().unwrap();
            let ConfigWrite::Conflict { revision } =
                write_config(&target, Provider::Claude, "{", opened.revision.as_deref(), true, true).unwrap()
            else {
                panic!("a new file should conflict with the missing file the editor read");
            };
            assert_eq!(read_config(&target, Provider::Claude, true).unwrap().text, r#"{"parent":true}"#);
            assert!(matches!(
                write_config(&target, Provider::Claude, "{}", revision.as_deref(), false, true).unwrap(),
                ConfigWrite::Saved { .. }
            ));
        }
        LOCK_AT.with(|lock| *lock.borrow_mut() = None);
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn formatting_keeps_json_key_order_and_toml_comments() {
        assert_eq!(
            format_config(Provider::Claude, r#"{"z":0,"a":{"y":1,"b":2}}"#).unwrap(),
            "{\n  \"z\": 0,\n  \"a\": {\n    \"y\": 1,\n    \"b\": 2\n  }\n}\n"
        );
        let text = "# intro\nmodel=  'gpt' # model\n[table] # table\nitems=[ 1 ,2 ]\nnotes=[\n  'a', # a\n  # last\n]\n# end\n";
        let formatted = "# intro\nmodel = 'gpt' # model\n[table] # table\nitems = [1, 2]\nnotes = [\n  'a', # a\n  # last\n]\n# end\n";
        assert_eq!(format_config(Provider::Codex, text).unwrap(), formatted);
        assert_eq!(format_config(Provider::Codex, formatted).unwrap(), formatted);
    }

    #[test]
    fn formatting_preserves_json_tokens_and_rejects_dotted_toml() {
        let json = r#"{"dup":9007199254740993,"dup":1.234567890123456789e+11,"escape":"\u0061"}"#;
        let formatted = format_config(Provider::Claude, json).unwrap();
        assert_eq!(formatted.matches("\"dup\"").count(), 2);
        for token in ["9007199254740993", "1.234567890123456789e+11", r#""\u0061""#] {
            assert!(formatted.contains(token), "{formatted}");
        }
        for text in [r#"{"a":"\ud800"}"#, r#"{"a":1e1000}"#] {
            assert!(parse_config(Provider::Claude, text).err().unwrap().to_string().contains("Claude Code may still accept"));
        }
        let text = "a.one = 1\nb = 2\na.two = 3\n";
        assert!(parse_config(Provider::Codex, text).is_ok());
        assert!(format_config(Provider::Codex, text).unwrap_err().contains("reorder dotted TOML keys"));
    }

    #[test]
    fn formatting_caps_output_during_serialization() {
        let text = format!("{{\"list\":[{}0]}}", "0,".repeat(SETTINGS_MAX as usize / 4));
        assert!(text.len() < SETTINGS_MAX as usize);
        assert!(format_config(Provider::Claude, &text).unwrap_err().contains("larger than"));
        let mut out = SettingsOutput(vec![0; SETTINGS_MAX as usize]);
        assert!(out.write_all(b" ").is_err());
        assert_eq!(out.0.len(), SETTINGS_MAX as usize);
    }

    #[test]
    fn codex_sync_warning_checks_the_actual_parent_and_child() {
        let root = dir("editor-sync-warning");
        let (parent, _) = account(&root, Provider::Codex, "parent");
        let state = SyncState { claude: None, codex: Some("parent".into()), on_start: false };
        let warning = |child| sync_child(&root, Provider::Codex, "child", &state, child);
        assert!(!warning(None));
        fs::write(parent.join("config.toml"), "broken = [").unwrap();
        assert!(!warning(None));
        fs::write(parent.join("config.toml"), "model = 'gpt'\n").unwrap();
        assert!(warning(None));
        assert!(!warning(Some(b"broken = [")));
        assert!(warning(Some(b"model = 'gpt'\n")));
        assert!(warning(Some(b"model = 'other'\n")));
        fs::remove_dir_all(root).unwrap();
    }

    /// Each file parses as nothing, so a warning tells that it was not parsed.
    #[test]
    fn a_crowded_parent_or_child_is_not_parsed_for_the_sync_warning() {
        let crowded = format!("a = [{}", "{},".repeat(1_300_000));
        assert!(crowded.len() < SETTINGS_MAX as usize);
        for provider in [Provider::Claude, Provider::Codex] {
            let root = dir("editor-sync-crowded");
            let (parent, _) = account(&root, provider, "parent");
            let file = config_file(provider, parent.to_str().unwrap()).unwrap();
            let state = SyncState { claude: Some("parent".into()), codex: Some("parent".into()), on_start: false };
            let warning = |child: &str| sync_child(&root, provider, "child", &state, Some(child.as_bytes()));
            fs::write(&file, &crowded).unwrap();
            assert!(warning("") && warning(&crowded));
            fs::write(&file, if provider == Provider::Claude { "{}" } else { "" }).unwrap();
            assert!(warning(&crowded));
            fs::write(&file, "broken = [").unwrap();
            assert!(!warning(&crowded), "a parent that is broken is not copied");
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn a_running_cli_refuses_the_hold_and_a_start_waits_through_save() {
        use std::{sync::mpsc, time::Duration};
        let root = dir("editor-account-hold");
        let (path, id) = account(&root, Provider::Codex, "work");
        let target = Target::open(&root, Provider::Codex, "work", &id).unwrap();
        let running = crate::account_use::running_on(&path.to_string_lossy());
        assert!(target.hold().unwrap_err().contains("in use"));
        assert!(!path.join("config.toml").exists());
        drop(running);

        let held = target.hold().unwrap();
        let (attempted, attempt) = mpsc::channel();
        let (started, start) = mpsc::channel();
        let settings = path.join("config.toml");
        let starter = std::thread::spawn(move || {
            attempted.send(()).unwrap();
            let _running = crate::account_use::running_on(&path.to_string_lossy());
            started.send(fs::read_to_string(settings).unwrap()).unwrap();
        });
        attempt.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            target
                .save_seeing("model = 'gpt'\n", None, false, |_| {
                    assert!(start.recv_timeout(Duration::from_millis(100)).is_err());
                })
                .unwrap(),
            ConfigWrite::Saved { .. }
        ));
        drop(held);
        assert_eq!(start.recv_timeout(Duration::from_secs(5)).unwrap(), "model = 'gpt'\n");
        starter.join().unwrap();
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_last_check_sees_content_identity_and_access_changes() {
        let root = dir("editor-last-check");
        let (path, id) = account(&root, Provider::Claude, "work");
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        let settings = path.join("settings.json");
        fs::write(&settings, "{}").unwrap();
        let change = |edit: &dyn Fn()| {
            let first = target.read().unwrap().unwrap().revision;
            let outcome = target.save_seeing("{\"save\":true}", Some(&first), false, |_| edit()).unwrap();
            let ConfigWrite::Conflict { revision: Some(revision) } = outcome else { panic!("{outcome:?}") };
            assert_ne!(revision, first);
            assert_eq!(target.read().unwrap().unwrap().revision, revision);
        };
        change(&|| fs::write(&settings, "{\"outside\":true}").unwrap());
        change(&|| {
            fs::rename(&settings, path.join("previous")).unwrap();
            fs::write(&settings, "{\"outside\":true}").unwrap();
        });
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&settings, fs::Permissions::from_mode(0o640)).unwrap();
            change(&|| fs::set_permissions(&settings, fs::Permissions::from_mode(0o600)).unwrap());
        }
        #[cfg(windows)]
        change(&|| icacls(&settings, &["/deny", "*S-1-5-7:(R)"]));
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{\"outside\":true}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&settings).unwrap().permissions().mode() & 0o777, 0o600);
        }
        #[cfg(windows)]
        assert!(crate::secret::acl::dacl_sddl(&settings).unwrap().contains("(D;"));
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    fn icacls(path: &Path, args: &[&str]) {
        let out = std::process::Command::new("icacls").arg(path).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[cfg(windows)]
    #[test]
    fn an_inherited_windows_dacl_remains_inherited() {
        let root = dir("editor-inherited");
        let (path, id) = account(&root, Provider::Claude, "work");
        let settings = path.join("settings.json");
        fs::write(&settings, "{}").unwrap();
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        let before = crate::secret::acl::dacl_sddl(&settings).unwrap();
        assert!(crate::secret::sddl_inherits_only(&before), "{before}");
        let revision = target.read().unwrap().unwrap().revision;
        assert!(matches!(target.save("{\"model\":\"opus\"}", Some(&revision), false).unwrap(), ConfigWrite::Saved { .. }));
        assert_eq!(crate::secret::acl::dacl_sddl(&settings).unwrap(), before);
        icacls(&path, &["/grant", "*S-1-5-7:(OI)(CI)(R)"]);
        let after = crate::secret::acl::dacl_sddl(&settings).unwrap();
        assert_ne!(after, before);
        assert!(crate::secret::sddl_inherits_only(&after), "{after}");
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_multiply_linked_file_is_refused_before_read_or_write() {
        let root = dir("editor-hardlink");
        let (path, id) = account(&root, Provider::Claude, "work");
        let other = root.join("other");
        fs::write(&other, "{}").unwrap();
        fs::hard_link(&other, path.join("settings.json")).unwrap();
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        assert!(target.open_file().unwrap_err().contains("more than one hard link"));
        assert!(target.save("{\"changed\":true}", None, false).unwrap_err().contains("more than one hard link"));
        assert_eq!(fs::read_to_string(other).unwrap(), "{}");
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_save_sweeps_stale_temps_and_reports_durability() {
        use std::{
            fs::FileTimes,
            time::{Duration, SystemTime},
        };
        let root = dir("editor-stale-temp");
        let (path, id) = account(&root, Provider::Claude, "work");
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        #[cfg(unix)]
        let stage = {
            drop(target.dir.save_stage(true).unwrap());
            path.join(".luna-settings-stage")
        };
        #[cfg(not(unix))]
        let stage = path;
        let stale = stage.join("settings.json.0011223344556677.luna-tmp");
        let fresh = stage.join("settings.json.0011223344556688.luna-tmp");
        let other = stage.join("unrelated.0011223344556677.luna-tmp");
        let age = SystemTime::now() - Duration::from_secs(600);
        for path in [&stale, &other] {
            fs::File::create(path).unwrap().set_times(FileTimes::new().set_modified(age)).unwrap();
        }
        fs::write(&fresh, "fresh").unwrap();
        assert!(matches!(target.save("{}", None, false).unwrap(), ConfigWrite::Saved { durability_error: None, .. }));
        assert!(!stale.exists());
        assert!(fresh.exists() && other.exists());
        let revision = target.read().unwrap().unwrap().revision;
        let outcome = target
            .save_with("{\"saved\":true}", Some(&revision), false, |_| {}, |_, _| Err(std::io::Error::other("injected test failure")))
            .unwrap();
        assert!(matches!(outcome, ConfigWrite::Saved { durability_error: Some(ref error), .. } if error.contains("The file was saved")));
        assert_eq!(fs::read_to_string(&target.path).unwrap(), "{\"saved\":true}");
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_substituted_unix_source_never_replaces_the_destination() {
        let root = dir("editor-stage-swap");
        let (path, id) = account(&root, Provider::Claude, "work");
        fs::write(path.join("settings.json"), "{}").unwrap();
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        let original = target.read().unwrap().unwrap().revision;
        let stage = path.join(".luna-settings-stage");
        let error = target
            .save_seeing("{\"intended\":true}", Some(&original), false, |temp| {
                fs::rename(stage.join(temp), stage.join("moved")).unwrap();
                fs::write(stage.join(temp), "{\"substitute\":true}").unwrap();
            })
            .unwrap_err();
        assert!(error.contains("staged settings file was replaced"), "{error}");
        assert_eq!(fs::read_to_string(path.join("settings.json")).unwrap(), "{}");
        drop(target);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_unix_file_with_an_extended_acl_is_left_as_is() {
        use std::os::fd::AsRawFd;
        let root = dir("editor-acl");
        let (path, id) = account(&root, Provider::Claude, "work");
        let settings = path.join("settings.json");
        fs::write(&settings, "{}").unwrap();
        let mut acl = 2u32.to_le_bytes().to_vec();
        // Linux's POSIX ACL xattr ABI, with a named user's read grant.
        // SAFETY: geteuid has no preconditions.
        let other = unsafe { libc::geteuid() } + 1;
        for (tag, mode, id) in [(1u16, 6u16, u32::MAX), (2, 4, other), (4, 4, u32::MAX), (16, 4, u32::MAX), (32, 0, u32::MAX)] {
            acl.extend(tag.to_le_bytes());
            acl.extend(mode.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        let file = fs::File::open(&settings).unwrap();
        // SAFETY: the live descriptor and initialized ACL bytes.
        assert_eq!(unsafe { libc::fsetxattr(file.as_raw_fd(), c"system.posix_acl_access".as_ptr(), acl.as_ptr().cast(), acl.len(), 0) }, 0);
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        let revision = target.read().unwrap().unwrap().revision;
        assert!(target.save("{\"changed\":true}", Some(&revision), false).unwrap_err().contains("extended ACL"));
        assert_eq!(fs::read_to_string(settings).unwrap(), "{}");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_mismatched_unix_group_is_refused() {
        let root = dir("editor-group");
        let file = fs::File::create(root.join("stage")).unwrap();
        let mut source = access(&file).unwrap();
        source.gid ^= 1;
        assert!(preserve_unix(&file, Some(&source)).unwrap_err().to_string().contains("owner, group"));
        fs::remove_dir_all(root).unwrap();
    }

    fn link_dir(link: &Path, destination: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(destination, link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(destination)
            .output()
            .unwrap()
            .status
            .success());
    }

    fn unlink_dir(link: &Path) {
        #[cfg(unix)]
        fs::remove_file(link).unwrap();
        #[cfg(windows)]
        fs::remove_dir(link).unwrap();
    }

    #[test]
    fn editor_refuses_traversal_wrong_identity_and_junctions() {
        let root = dir("editor-escape");
        let (path, id) = account(&root, Provider::Claude, "work");
        let outside = dir("editor-outside");
        let sentinel = outside.join("settings.json");
        fs::write(&sentinel, r#"{"outside":true}"#).unwrap();
        let account_link = path.with_file_name("link");
        link_dir(&account_link, &outside);
        for name in ["..", "../outside", "work/..", "link"] {
            assert!(Target::open(&root, Provider::Claude, name, &id).is_err(), "{name}");
        }
        assert!(Target::open(&root, Provider::Claude, "work", "wrong-id").is_err());
        let file_link = path.join("settings.json");
        link_dir(&file_link, &outside);
        let target = Target::open(&root, Provider::Claude, "work", &id).unwrap();
        assert!(target.open_file().unwrap_err().contains("where it points"));
        assert!(write_config(&target, Provider::Claude, "{}", None, true, false).is_err());
        unlink_dir(&file_link);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&sentinel, &file_link).unwrap();
            assert!(target.read().is_err());
            assert!(write_config(&target, Provider::Claude, "{}", None, true, false).is_err());
            fs::remove_file(&file_link).unwrap();
        }
        assert!(Target::open(&root, Provider::Codex, "work", &id).is_err());
        assert_eq!(fs::read_to_string(&sentinel).unwrap(), r#"{"outside":true}"#);
        drop(target);
        unlink_dir(&account_link);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }
}
