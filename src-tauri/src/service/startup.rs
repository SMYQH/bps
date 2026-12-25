use bridge::Result;
use std::io;
use winreg::{
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    RegKey, RegValue,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const ERROR: &str = "autostart";

fn optional<T>(value: io::Result<T>) -> Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(ERROR),
    }
}

pub(super) struct Startup {
    name: &'static str,
    command: String,
    registered: Option<String>,
    approval: Option<RegValue>,
    pub machine_registered: bool,
}

impl Startup {
    pub fn read(portable: bool) -> Result<Self> {
        let name = if portable {
            "Smarter GPT Portable"
        } else {
            "Smarter GPT"
        };
        let exe = std::env::current_exe().map_err(|_| ERROR)?;
        let command = format!("\"{}\"", exe.to_str().ok_or(ERROR)?);
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let registered = optional(user.open_subkey(RUN).and_then(|key| key.get_value(name)))?;
        let approval = optional(
            user.open_subkey(APPROVED)
                .and_then(|key| key.get_raw_value(name)),
        )?;
        // Older elevated builds wrote this name under HKLM. Never change another user's startup policy.
        let machine_registered = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(RUN)
            .and_then(|key| key.get_value::<String, _>(name))
            .is_ok_and(|value| !value.trim().is_empty());
        Ok(Self {
            name,
            machine_registered,
            command,
            registered,
            approval,
        })
    }

    fn disabled_by_windows(&self) -> bool {
        self.approval
            .as_ref()
            .is_some_and(|v| matches!(v.bytes.first(), Some(3 | 7)))
    }
    pub fn enabled(&self) -> bool {
        self.registered
            .as_ref()
            .is_some_and(|v| v.eq_ignore_ascii_case(&self.command))
            && !self.disabled_by_windows()
    }
    pub fn other_command(&self) -> Option<&str> {
        self.registered
            .as_deref()
            .filter(|v| !v.eq_ignore_ascii_case(&self.command))
    }
    pub fn remove_other(&self, expected: &str) -> Result<()> {
        if self.other_command() != Some(expected) {
            return Err("stale");
        }
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN, winreg::enums::KEY_READ | winreg::enums::KEY_SET_VALUE)
            .map_err(|_| ERROR)?;
        if key.get_value::<String, _>(self.name).as_deref().ok() != Some(expected) {
            return Err("stale");
        }
        key.delete_value(self.name).map_err(|_| ERROR)
    }
    pub fn apply(&self, enabled: bool, id: &str) -> Result<()> {
        if enabled == self.enabled() {
            return Ok(());
        }
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = user.create_subkey(RUN).map_err(|_| ERROR)?;
        // Keep command lines in HKCU. Portable data files must never supply a startup command.
        let (backup, _) = user.create_subkey(backup_path(id)?).map_err(|_| ERROR)?;
        if let Some(previous) = &self.registered {
            backup.set_value("Previous", previous).map_err(|_| ERROR)?;
        }
        if enabled && self.disabled_by_windows() {
            backup
                .set_raw_value("Approval", self.approval.as_ref().unwrap())
                .map_err(|_| ERROR)?;
        }
        let next = if enabled { self.command.as_str() } else { "" };
        backup.set_value("Expected", &next).map_err(|_| ERROR)?;
        backup.set_value("Name", &self.name).map_err(|_| ERROR)?;
        drop(backup);
        if enabled {
            key.set_value(self.name, &self.command).map_err(|_| ERROR)?;
            if self.disabled_by_windows() {
                let (approval, _) = user.create_subkey(APPROVED).map_err(|_| ERROR)?;
                optional(approval.delete_value(self.name))?;
            }
        } else {
            optional(key.delete_value(self.name))?;
        }
        Ok(())
    }
}

fn backup_path(id: &str) -> Result<String> {
    let id = uuid::Uuid::parse_str(id).map_err(|_| ERROR)?;
    Ok(format!(r"Software\SMYQH\Smarter GPT\Recovery\{id}"))
}

pub(crate) fn finish(id: &str, committed: bool) -> Result<()> {
    let path = backup_path(id)?;
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let Some(backup) = optional(user.open_subkey(&path))? else {
        return Ok(());
    };
    if !committed {
        if let Some(name) = optional(backup.get_value::<String, _>("Name"))? {
            if !matches!(name.as_str(), "Smarter GPT" | "Smarter GPT Portable") {
                return Err(ERROR);
            }
            let expected: String = backup.get_value("Expected").map_err(|_| ERROR)?;
            let previous: Option<String> = optional(backup.get_value("Previous"))?;
            let current: Option<String> =
                optional(user.open_subkey(RUN).and_then(|key| key.get_value(&name)))?;
            if current.as_deref().unwrap_or_default() == expected || current == previous {
                if let Some(value) = optional(backup.get_raw_value("Approval"))? {
                    if optional(
                        user.open_subkey(APPROVED)
                            .and_then(|key| key.get_raw_value(&name)),
                    )?
                    .is_none()
                    {
                        let (approval, _) = user.create_subkey(APPROVED).map_err(|_| ERROR)?;
                        approval.set_raw_value(&name, &value).map_err(|_| ERROR)?;
                    }
                }
                if current != previous {
                    let (key, _) = user.create_subkey(RUN).map_err(|_| ERROR)?;
                    if let Some(value) = previous {
                        key.set_value(&name, &value).map_err(|_| ERROR)?;
                    } else {
                        optional(key.delete_value(&name))?;
                    }
                }
            }
        }
    }
    drop(backup);
    user.delete_subkey(path).map_err(|_| ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_current_executable_counts_as_enabled() {
        let mut startup = Startup {
            name: "Smarter GPT Portable",
            command: r#""D:\new\Smarter GPT.exe""#.into(),
            registered: Some(r#""D:\old\Smarter GPT.exe""#.into()),
            approval: None,
            machine_registered: false,
        };
        assert!(!startup.enabled());
        assert!(startup.other_command().is_some());
        startup.registered = Some(startup.command.clone());
        assert!(startup.other_command().is_none());
        assert!(startup.enabled());
        startup.approval = Some(RegValue {
            vtype: winreg::enums::REG_BINARY,
            bytes: vec![3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
        });
        assert!(!startup.enabled());
    }
}
