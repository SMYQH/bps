use bridge::Result;
use std::io;
use winreg::{enums::HKEY_CURRENT_USER, RegKey, RegValue};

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
        Ok(Self {
            name,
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
    pub fn apply(&self, enabled: bool) -> Result<()> {
        if enabled == self.enabled() {
            return Ok(());
        }
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = user.create_subkey(RUN).map_err(|_| ERROR)?;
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
    pub fn restore(&self, enabled: bool) -> Result<()> {
        if enabled == self.enabled() {
            return Ok(());
        }
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = user.create_subkey(RUN).map_err(|_| ERROR)?;
        match &self.registered {
            Some(previous) => key.set_value(self.name, previous).map_err(|_| ERROR)?,
            None => {
                optional(key.delete_value(self.name))?;
            }
        }
        if enabled && self.disabled_by_windows() {
            let (approval, _) = user.create_subkey(APPROVED).map_err(|_| ERROR)?;
            approval
                .set_raw_value(self.name, self.approval.as_ref().unwrap())
                .map_err(|_| ERROR)?;
        }
        Ok(())
    }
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
        };
        assert!(!startup.enabled());
        startup.registered = Some(startup.command.clone());
        assert!(startup.enabled());
        startup.approval = Some(RegValue {
            vtype: winreg::enums::REG_BINARY,
            bytes: vec![3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
        });
        assert!(!startup.enabled());
    }
}
