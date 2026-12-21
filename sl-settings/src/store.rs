//! The settings store itself: declarations, the layered override scopes, typed
//! access, and TOML persistence.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::SettingError;
use crate::toml_format::{self, Entry};
use crate::value::{SettingKind, SettingValue};

/// Which override layer a value is read from or written to.
///
/// The effective value of a setting is resolved by consulting the layers in
/// order — an [`Account`](Scope::Account) override wins over a
/// [`Global`](Scope::Global) override, which wins over the declared default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// The machine-wide (per-install) override layer, shared by every account.
    Global,
    /// The per-account override layer, loaded when an account logs in and
    /// cleared when it logs out.
    Account,
}

/// A setting's declaration: the default value that fixes its type, a
/// human-readable comment, and whether it is written to disk.
///
/// Declarations are registered once at program start and are the source of
/// truth for every setting's type and default; the reference viewer's
/// equivalent is a control loaded from `settings.xml`.
#[derive(Debug, Clone)]
pub struct SettingDecl {
    /// The default value, returned when no override is present. Its
    /// [`SettingValue::kind`] fixes the setting's type.
    default: SettingValue,
    /// A short human-readable description, shown by a raw settings editor and
    /// written as the comment above the setting in the persisted TOML.
    comment: String,
    /// The section path the setting is grouped under in the persisted TOML
    /// (e.g. `["spacenav", "flycam"]` → `[spacenav.flycam]`). Empty places the
    /// setting at the document root.
    section: Vec<String>,
    /// Whether overrides of this setting are persisted to disk. A transient
    /// (runtime-only) setting sets this `false`.
    persist: bool,
    /// Whether a raw settings editor should skip this setting — mechanical UI
    /// state (window geometry, table sort orders) that is persisted but is not
    /// a knob anyone debugs by hand. The reference viewer's equivalent is
    /// `LLControlVariable::isHiddenFromSettingsEditor`.
    editor_hidden: bool,
}

impl SettingDecl {
    /// The default value returned when no override is set.
    #[must_use]
    pub const fn default(&self) -> &SettingValue {
        &self.default
    }

    /// The declared type of this setting.
    #[must_use]
    pub const fn kind(&self) -> SettingKind {
        self.default.kind()
    }

    /// The human-readable description.
    #[must_use]
    pub fn comment(&self) -> &str {
        &self.comment
    }

    /// The section path this setting is grouped under in the persisted file.
    #[must_use]
    pub fn section(&self) -> &[String] {
        &self.section
    }

    /// Whether overrides of this setting are written to disk.
    #[must_use]
    pub const fn persist(&self) -> bool {
        self.persist
    }

    /// Whether a raw settings editor should skip this setting (see the field
    /// doc: persisted mechanical UI state, not a debuggable knob).
    #[must_use]
    pub const fn editor_hidden(&self) -> bool {
        self.editor_hidden
    }
}

/// A typed, persistent settings store.
///
/// Settings are [`register`](SettingsStore::register)ed once with a typed
/// default, then read and written by name. Reads resolve through the
/// [`Scope`] layers (account → global → default); writes target one scope. Each
/// scope's overrides load from and save to a TOML file independently, so the
/// global file is shared while a per-account file is swapped on login.
#[expect(
    clippy::module_name_repetitions,
    reason = "re-exported at the crate root as `sl_settings::SettingsStore`, where it reads clearly"
)]
#[derive(Debug, Clone, Default)]
pub struct SettingsStore {
    /// Every registered setting, keyed by name (sorted for a stable editor
    /// order).
    decls: BTreeMap<String, SettingDecl>,
    /// The global override layer.
    global: BTreeMap<String, SettingValue>,
    /// The per-account override layer.
    account: BTreeMap<String, SettingValue>,
    /// The global overrides held for saving ([`hold_saved`]): what was
    /// overridden (or `None`, nothing) when the hold began.
    ///
    /// [`hold_saved`]: SettingsStore::hold_saved
    held_global: BTreeMap<String, Option<SettingValue>>,
    /// The per-account overrides held for saving.
    held_account: BTreeMap<String, Option<SettingValue>>,
}

impl SettingsStore {
    /// An empty store with no settings registered.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a persisted setting with a typed default and a description, at
    /// the document root of the persisted file.
    ///
    /// The `default`'s type fixes the setting's type: later writes of a
    /// different type are rejected. Registering a name twice is an error, since
    /// declaration is a one-time startup action. Use
    /// [`register_in`](SettingsStore::register_in) to group the setting under a
    /// section.
    ///
    /// # Errors
    ///
    /// [`SettingError::AlreadyRegistered`] if `name` is already registered.
    pub fn register(
        &mut self,
        name: impl Into<String>,
        default: SettingValue,
        comment: impl Into<String>,
    ) -> Result<(), SettingError> {
        self.declare(
            name.into(),
            default,
            comment.into(),
            Vec::new(),
            true,
            false,
        )
    }

    /// Register a persisted setting grouped under a section of the persisted
    /// file (e.g. `["spacenav", "flycam"]` → `[spacenav.flycam]`).
    ///
    /// Otherwise identical to [`register`](SettingsStore::register).
    ///
    /// # Errors
    ///
    /// [`SettingError::AlreadyRegistered`] if `name` is already registered.
    pub fn register_in(
        &mut self,
        section: &[&str],
        name: impl Into<String>,
        default: SettingValue,
        comment: impl Into<String>,
    ) -> Result<(), SettingError> {
        self.declare(
            name.into(),
            default,
            comment.into(),
            section_path(section),
            true,
            false,
        )
    }

    /// Register a persisted setting that a raw settings editor should skip —
    /// mechanical UI state (window geometry, table sort orders) that is saved
    /// and restored but is not a knob anyone debugs by hand (the reference
    /// viewer's `hide_from_settings_editor`).
    ///
    /// Otherwise identical to [`register_in`](SettingsStore::register_in).
    ///
    /// # Errors
    ///
    /// [`SettingError::AlreadyRegistered`] if `name` is already registered.
    pub fn register_hidden_in(
        &mut self,
        section: &[&str],
        name: impl Into<String>,
        default: SettingValue,
        comment: impl Into<String>,
    ) -> Result<(), SettingError> {
        self.declare(
            name.into(),
            default,
            comment.into(),
            section_path(section),
            true,
            true,
        )
    }

    /// Register a transient (runtime-only, never persisted) setting.
    ///
    /// Behaves like [`register`](SettingsStore::register) but its overrides are
    /// skipped by [`save_scope`](SettingsStore::save_scope), so its section is
    /// irrelevant.
    ///
    /// # Errors
    ///
    /// [`SettingError::AlreadyRegistered`] if `name` is already registered.
    pub fn register_transient(
        &mut self,
        name: impl Into<String>,
        default: SettingValue,
        comment: impl Into<String>,
    ) -> Result<(), SettingError> {
        self.declare(
            name.into(),
            default,
            comment.into(),
            Vec::new(),
            false,
            false,
        )
    }

    /// Shared body of the `register*` methods.
    fn declare(
        &mut self,
        name: String,
        default: SettingValue,
        comment: String,
        section: Vec<String>,
        persist: bool,
        editor_hidden: bool,
    ) -> Result<(), SettingError> {
        if self.decls.contains_key(&name) {
            return Err(SettingError::AlreadyRegistered(name));
        }
        let decl = SettingDecl {
            default,
            comment,
            section,
            persist,
            editor_hidden,
        };
        let kind = decl.kind();
        let _prev = self.decls.insert(name.clone(), decl);
        self.retype_untyped_overrides(&name, kind);
        Ok(())
    }

    /// Re-read any override of `name` that was loaded before this declaration
    /// arrived, now that the declared type is known.
    ///
    /// A scope file is loaded against the declarations the store holds at that
    /// moment, and an entry whose setting is not declared yet has its type
    /// *inferred* from the TOML shape — so a saved `RenderAvatarComplexityMode
    /// = 2` lands as an [`I32`](SettingValue::I32) whatever the setting is
    /// really declared as. Registration order is not something a feature can be
    /// asked to get right (the viewer loads the global scope before the Bevy
    /// app exists, and a plugin that registers from a `Startup` system is
    /// necessarily later), so the reconciliation happens here instead: the
    /// stored value is re-read at the declared type, and dropped if it cannot
    /// be — the same outcome a declared load gives a value that no longer fits.
    ///
    /// Without this, every such setting silently reverted to its default on
    /// every run, and a write-back of the loaded value (the preferences
    /// Cancel-revert) was rejected for the type the file was never read at.
    fn retype_untyped_overrides(&mut self, name: &str, kind: SettingKind) {
        for scope in [Scope::Global, Scope::Account] {
            let map = self.scope_map_mut(scope);
            let Some(value) = map.get(name) else {
                continue;
            };
            if value.kind() == kind {
                continue;
            }
            let _prev = match value.retyped_as(kind) {
                Some(retyped) => map.insert(name.to_owned(), retyped),
                None => map.remove(name),
            };
        }
    }

    /// The declaration of a registered setting, or `None` if it is unknown.
    #[must_use]
    pub fn declaration(&self, name: &str) -> Option<&SettingDecl> {
        self.decls.get(name)
    }

    /// Replace a registered setting's comment — the description a raw settings
    /// editor shows and the writer places above the value in the persisted file.
    ///
    /// Separate from registration because the comment can arrive **later** than
    /// the declaration does: a caller that keeps its descriptions somewhere this
    /// crate cannot read (the viewer looks them up in a translation bundle that
    /// finishes loading some frames after startup) registers with none and fills
    /// it in when it has one. Nothing else about the declaration moves, so a
    /// value written before the comment arrived is still the same setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if `name` is not registered.
    pub fn set_comment(
        &mut self,
        name: &str,
        comment: impl Into<String>,
    ) -> Result<(), SettingError> {
        let decl = self
            .decls
            .get_mut(name)
            .ok_or_else(|| SettingError::UnknownSetting(name.to_owned()))?;
        decl.comment = comment.into();
        Ok(())
    }

    /// The names of every registered setting, in sorted order.
    ///
    /// A raw settings editor iterates this to list every setting generically.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.decls.keys().map(String::as_str)
    }

    /// The effective value of a setting: the account override if present, else
    /// the global override, else the declared default. `None` if the name is
    /// neither registered nor overridden.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&SettingValue> {
        self.account
            .get(name)
            .or_else(|| self.global.get(name))
            .or_else(|| self.decls.get(name).map(SettingDecl::default))
    }

    /// Whether `name` has already been **declared** (by any of the `register*`
    /// methods).
    ///
    /// Registration is once per setting, and a second attempt is an error — but
    /// a caller can legitimately meet the same setting twice: a floater that
    /// opens per subject is spawned afresh each time its window is opened, and
    /// its geometry keys are the same every time. Such a caller asks first
    /// rather than registering and swallowing the error, so a real duplicate —
    /// two different settings claiming one name — still reports.
    #[must_use]
    pub fn is_registered(&self, name: &str) -> bool {
        self.decls.contains_key(name)
    }

    /// Whether any scope currently overrides `name` — an account or global
    /// value is set — as opposed to the setting resolving to its declared
    /// default.
    ///
    /// A caller that must tell "the user saved this" apart from "this is just
    /// the default" (a floater seeding its remembered geometry only when one
    /// was stored) checks this rather than [`get`](SettingsStore::get), which
    /// can never distinguish the two.
    #[must_use]
    pub fn is_overridden(&self, name: &str) -> bool {
        self.account.contains_key(name) || self.global.contains_key(name)
    }

    /// The override a single scope holds for `name`, if any — unlike
    /// [`get`](SettingsStore::get) this does not fall through to the other
    /// scope or the declared default.
    ///
    /// A caller that snapshots and later restores one scope's state (the
    /// preferences floater's revert-on-cancel) reads this per scope so the
    /// restore can distinguish "set the old override back" from "there was no
    /// override — reset to default".
    #[must_use]
    pub fn get_override(&self, scope: Scope, name: &str) -> Option<&SettingValue> {
        self.scope_map(scope).get(name)
    }

    /// Write a value to a scope's override layer.
    ///
    /// The value's type must match the setting's declared type.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if the setting is not registered, or
    /// [`SettingError::TypeMismatch`] if `value` has the wrong type.
    pub fn set(
        &mut self,
        scope: Scope,
        name: &str,
        value: SettingValue,
    ) -> Result<(), SettingError> {
        let Some(decl) = self.decls.get(name) else {
            return Err(SettingError::UnknownSetting(name.to_owned()));
        };
        let expected = decl.kind();
        let found = value.kind();
        if expected != found {
            return Err(SettingError::TypeMismatch {
                name: name.to_owned(),
                expected,
                found,
            });
        }
        let _prev = self.scope_map_mut(scope).insert(name.to_owned(), value);
        Ok(())
    }

    /// Replace a registered setting's declared default.
    ///
    /// The override layers are untouched, so only settings currently resolving
    /// to their default change their effective value, and persistence is
    /// unaffected (defaults are never written to disk). This is how a dynamic
    /// default source — the viewer's active UI skin supplying its colour
    /// palette — feeds the store; the reference viewer's analogue is the
    /// per-skin `colors.xml` layer under the user's `colors.xml` overrides.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if the setting is not registered, or
    /// [`SettingError::TypeMismatch`] if `value` does not have the declared
    /// type (a default swap must never retype a setting).
    pub fn set_default(&mut self, name: &str, value: SettingValue) -> Result<(), SettingError> {
        let Some(decl) = self.decls.get_mut(name) else {
            return Err(SettingError::UnknownSetting(name.to_owned()));
        };
        let expected = decl.kind();
        let found = value.kind();
        if expected != found {
            return Err(SettingError::TypeMismatch {
                name: name.to_owned(),
                expected,
                found,
            });
        }
        decl.default = value;
        Ok(())
    }

    /// Turn a registered setting's persistence on or off after the fact.
    ///
    /// Declaration fixes whether a setting is written to disk, and nothing that
    /// merely *writes* a value may change that. One caller may: the RLV
    /// `@setdebug_<name>=force` write site, which has to honour the reference's
    /// rule that **a value a script wrote never reaches the user's settings
    /// file** — `RlvExtGetSet::processCommand` ends every successful write with
    /// `pSetting->setPersist(...)`, switching persistence off for as long as the
    /// stored value is not the declared default. This is that `setPersist`.
    ///
    /// The override layers are untouched: the effective value does not change,
    /// only whether [`save_scope`](SettingsStore::save_scope) will write it out.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if the setting is not registered.
    pub fn set_persist(&mut self, name: &str, persist: bool) -> Result<(), SettingError> {
        let Some(decl) = self.decls.get_mut(name) else {
            return Err(SettingError::UnknownSetting(name.to_owned()));
        };
        decl.persist = persist;
        Ok(())
    }

    /// Hold what [`save_scope`](SettingsStore::save_scope) writes for `name` in
    /// `scope` at its override now, whatever the live value does until
    /// [`release_saved`](SettingsStore::release_saved).
    ///
    /// The one caller is RLV's field-of-view clamp: while an object limits the
    /// field of view, a change the user makes holds for the session only, and
    /// the angle they chose before is what is saved, and what comes back when
    /// the clamp goes. Holding a setting already held keeps the first hold.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if the setting is not registered.
    pub fn hold_saved(&mut self, scope: Scope, name: &str) -> Result<(), SettingError> {
        if !self.decls.contains_key(name) {
            return Err(SettingError::UnknownSetting(name.to_owned()));
        }
        let current = self.scope_map(scope).get(name).cloned();
        let _held = self
            .held_map_mut(scope)
            .entry(name.to_owned())
            .or_insert(current);
        Ok(())
    }

    /// End a [`hold_saved`](SettingsStore::hold_saved) and put the held
    /// override back as the live one, the live value of the hold's time lost.
    /// Returns whether a hold was released.
    pub fn release_saved(&mut self, scope: Scope, name: &str) -> bool {
        let Some(held) = self.held_map_mut(scope).remove(name) else {
            return false;
        };
        let map = self.scope_map_mut(scope);
        match held {
            Some(value) => {
                let _previous = map.insert(name.to_owned(), value);
            }
            None => {
                let _previous = map.remove(name);
            }
        }
        true
    }

    /// Whether `name` in `scope` is held for saving.
    #[must_use]
    pub fn is_saved_held(&self, scope: Scope, name: &str) -> bool {
        self.held_map(scope).contains_key(name)
    }

    /// The held-for-saving map for a scope.
    const fn held_map(&self, scope: Scope) -> &BTreeMap<String, Option<SettingValue>> {
        match scope {
            Scope::Global => &self.held_global,
            Scope::Account => &self.held_account,
        }
    }

    /// The mutable held-for-saving map for a scope.
    const fn held_map_mut(&mut self, scope: Scope) -> &mut BTreeMap<String, Option<SettingValue>> {
        match scope {
            Scope::Global => &mut self.held_global,
            Scope::Account => &mut self.held_account,
        }
    }

    /// Remove a setting's override in one scope, reverting it to the next layer
    /// down. Returns whether an override was actually present.
    pub fn reset(&mut self, scope: Scope, name: &str) -> bool {
        self.scope_map_mut(scope).remove(name).is_some()
    }

    /// Drop every override in a scope (e.g. the account layer on logout).
    pub fn clear_scope(&mut self, scope: Scope) {
        self.scope_map_mut(scope).clear();
        self.held_map_mut(scope).clear();
    }

    /// The override map for a scope.
    const fn scope_map(&self, scope: Scope) -> &BTreeMap<String, SettingValue> {
        match scope {
            Scope::Global => &self.global,
            Scope::Account => &self.account,
        }
    }

    /// The mutable override map for a scope.
    const fn scope_map_mut(&mut self, scope: Scope) -> &mut BTreeMap<String, SettingValue> {
        match scope {
            Scope::Global => &mut self.global,
            Scope::Account => &mut self.account,
        }
    }

    /// Write a scope's persistable overrides to a TOML file, replacing it
    /// atomically.
    ///
    /// Each override is written as a commented `name = value` line, grouped into
    /// its declared section (see [`register_in`](SettingsStore::register_in));
    /// the value's type is not written, since it is fixed by the declaration.
    /// Overrides of transient settings (and only those) are skipped; overrides
    /// of not-yet-registered settings are kept at the document root, so a value
    /// from a newer version is not lost on round-trip.
    ///
    /// The write goes through [`crate::atomic_file::write_atomically`], not a truncating
    /// whole-file write: this file is the only copy of the user's preferences,
    /// and a crash, a full disk or a kill partway through an `O_TRUNC` write
    /// leaves it empty or half-written. A reader here sees the whole old file or
    /// the whole new one.
    ///
    /// # Errors
    ///
    /// [`SettingError::Io`] if the file cannot be written — in which case the
    /// existing file is left exactly as it was.
    pub fn save_scope(&self, scope: Scope, path: impl AsRef<Path>) -> Result<(), SettingError> {
        crate::atomic_file::write_atomically(path.as_ref(), &self.serialize_scope(scope))?;
        Ok(())
    }

    /// Serialize a scope's persistable overrides to the TOML text
    /// [`save_scope`](Self::save_scope) would write, without touching the
    /// filesystem — so a caller can serialize cheaply on its own thread and
    /// move the disk write onto a background task.
    #[must_use]
    pub fn serialize_scope(&self, scope: Scope) -> String {
        let mut entries: Vec<Entry<'_>> = Vec::new();
        // A setting held for saving is written as it was when the hold began.
        let held = self.held_map(scope);
        let mut saved: BTreeMap<&str, &SettingValue> = self
            .scope_map(scope)
            .iter()
            .filter(|(name, _value)| !held.contains_key(name.as_str()))
            .map(|(name, value)| (name.as_str(), value))
            .collect();
        saved.extend(
            held.iter()
                .filter_map(|(name, value)| value.as_ref().map(|value| (name.as_str(), value))),
        );
        for (name, value) in saved {
            match self.decls.get(name) {
                Some(decl) if decl.persist() => entries.push(Entry {
                    name,
                    value,
                    section: decl.section(),
                    comment: decl.comment(),
                }),
                // A transient setting is never persisted.
                Some(_decl) => {}
                // An override of a setting this build does not declare is kept
                // (forward compatibility), at the document root with no comment.
                None => entries.push(Entry {
                    name,
                    value,
                    section: &[],
                    comment: "",
                }),
            }
        }
        toml_format::to_toml(&entries)
    }

    /// Load a scope's overrides from a TOML file, replacing that scope's current
    /// overrides.
    ///
    /// A missing file is not an error: the scope is left untouched and `false`
    /// is returned. An entry whose value no longer fits a registered setting's
    /// declared type (a type changed across versions) is dropped, while an
    /// entry for a not-yet-registered setting is kept for forward
    /// compatibility.
    ///
    /// Loading before every setting is registered is allowed and lossless: an
    /// entry read before its declaration arrived is re-read at the declared
    /// type when it does (see `retype_untyped_overrides`), so a feature that
    /// registers late does not cost the user their saved value.
    ///
    /// # Errors
    ///
    /// [`SettingError::Io`] for an I/O error other than the file being absent,
    /// or [`SettingError::Toml`] if the file is not valid TOML.
    pub fn load_scope(
        &mut self,
        scope: Scope,
        path: impl AsRef<Path>,
    ) -> Result<bool, SettingError> {
        let text = match fs_err::read_to_string(path.as_ref()) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let map =
            toml_format::from_toml(&text, &|name| self.decls.get(name).map(SettingDecl::kind))?;
        *self.scope_map_mut(scope) = map;
        Ok(true)
    }

    /// The effective boolean value of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not a boolean.
    pub fn get_bool(&self, name: &str) -> Result<bool, SettingError> {
        let value = self.require(name)?;
        value
            .as_bool()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::Bool))
    }

    /// The effective signed-integer value of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not a signed integer.
    pub fn get_i32(&self, name: &str) -> Result<i32, SettingError> {
        let value = self.require(name)?;
        value
            .as_i32()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::I32))
    }

    /// The effective unsigned-integer value of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not an unsigned integer.
    pub fn get_u32(&self, name: &str) -> Result<u32, SettingError> {
        let value = self.require(name)?;
        value
            .as_u32()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::U32))
    }

    /// The effective float value of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not a float.
    pub fn get_f32(&self, name: &str) -> Result<f32, SettingError> {
        let value = self.require(name)?;
        value
            .as_f32()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::F32))
    }

    /// The effective string value of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not a string.
    pub fn get_str(&self, name: &str) -> Result<&str, SettingError> {
        let value = self.require(name)?;
        value
            .as_str()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::String))
    }

    /// The effective RGB colour of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not an RGB colour.
    pub fn get_color3(&self, name: &str) -> Result<[f32; 3], SettingError> {
        let value = self.require(name)?;
        value
            .as_color3()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::Color3))
    }

    /// The effective RGBA colour of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not an RGBA colour.
    pub fn get_color4(&self, name: &str) -> Result<[f32; 4], SettingError> {
        let value = self.require(name)?;
        value
            .as_color4()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::Color4))
    }

    /// The effective `f32` 3-vector of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not an `f32` 3-vector.
    pub fn get_vec3(&self, name: &str) -> Result<[f32; 3], SettingError> {
        let value = self.require(name)?;
        value
            .as_vec3()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::Vec3))
    }

    /// The effective `f64` 3-vector of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not an `f64` 3-vector.
    pub fn get_vec3d(&self, name: &str) -> Result<[f64; 3], SettingError> {
        let value = self.require(name)?;
        value
            .as_vec3d()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::Vec3d))
    }

    /// The effective rectangle of a setting.
    ///
    /// # Errors
    ///
    /// [`SettingError::UnknownSetting`] if unknown, or
    /// [`SettingError::TypeMismatch`] if it is not a rectangle.
    pub fn get_rect(&self, name: &str) -> Result<[i32; 4], SettingError> {
        let value = self.require(name)?;
        value
            .as_rect()
            .ok_or_else(|| type_mismatch(name, value, SettingKind::Rect))
    }

    /// The effective value of a setting, or [`SettingError::UnknownSetting`].
    fn require(&self, name: &str) -> Result<&SettingValue, SettingError> {
        self.get(name)
            .ok_or_else(|| SettingError::UnknownSetting(name.to_owned()))
    }
}

/// Turn a borrowed section path into the owned form stored in a
/// [`SettingDecl`].
fn section_path(section: &[&str]) -> Vec<String> {
    section
        .iter()
        .map(|segment| (*segment).to_owned())
        .collect()
}

/// Build the [`SettingError::TypeMismatch`] for a typed getter whose
/// `requested` type did not match the stored `value`.
fn type_mismatch(name: &str, value: &SettingValue, requested: SettingKind) -> SettingError {
    SettingError::TypeMismatch {
        name: name.to_owned(),
        expected: value.kind(),
        found: requested,
    }
}
