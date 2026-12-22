//! Enforced mode on Windows: outbound UDP block rules in Windows Defender Firewall, scoped to the
//! game's executables, through the firewall's COM interface (no PowerShell, no console window).
//!
//! The rule group and names match v2, so v3 cleans up rules v2 left behind.

use std::path::PathBuf;

use myc_core::plan::{Firewall, parse_fingerprint};
use windows::Win32::Foundation::{VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::{
    INetFwPolicy2, INetFwRule, INetFwRules, NET_FW_ACTION_BLOCK, NET_FW_IP_PROTOCOL_UDP, NET_FW_PROFILE2_ALL,
    NET_FW_RULE_DIR_OUT, NetFwPolicy2, NetFwRule,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDispatch};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH, VariantClear};
use windows::core::{BSTR, Interface};

use super::ComGuard;

pub const GROUP: &str = "MakeYourChoice RegionLock";
const PORTS: &str = "7770-7820";
/// Addresses per rule to start with. Windows refuses a rule whose address list is too long, with
/// "The system cannot find the file specified" (v2 hit it too); a refused rule is split in half
/// and tried again, down to `MIN_CHUNK`.
const CHUNK: usize = 300;
const MIN_CHUNK: usize = 16;
const DESCRIPTION: &str = "Blocks Dead by Daylight game-server UDP traffic to regions you didn't choose.";

fn rule_name(n: usize) -> String {
    format!("{GROUP} {n}")
}

/// The rule description, which carries the plan's fingerprint. Windows stores rules as
/// `|`-separated text, and refuses (E_INVALIDARG when the rule is added) any field holding a `|`.
fn rule_description(fingerprint: &str) -> String {
    format!("{fingerprint} - {DESCRIPTION}")
}

/// The fingerprint in a description written by [`rule_description`]; none for v2's rules.
fn description_fingerprint(description: &str) -> Option<String> {
    let (fingerprint, _) = description.split_once(" - ")?;
    parse_fingerprint(fingerprint).map(|_| fingerprint.to_owned())
}

fn policy() -> windows::core::Result<INetFwPolicy2> {
    // SAFETY: creating an in-process COM object on a thread with COM initialized.
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
}

fn err(e: windows::core::Error) -> String {
    format!("{} (0x{:08X})", e.message(), e.code().0)
}

/// Whether our rules exist and what they allow. Reads only, no rights needed.
pub fn observe() -> Firewall {
    let _com = ComGuard::new();
    let Ok(policy) = policy() else { return Firewall::Unknown };
    // SAFETY: COM calls on valid interface pointers.
    unsafe {
        let Ok(rules) = policy.Rules() else { return Firewall::Unknown };
        match rules.Item(&BSTR::from(rule_name(1))) {
            Ok(rule) => {
                let in_group = rule.Grouping().map(|g| g == GROUP).unwrap_or(false);
                if !in_group {
                    return Firewall::Absent;
                }
                let description = rule.Description().map(|d| d.display().to_string()).unwrap_or_default();
                Firewall::Present { fingerprint: description_fingerprint(&description) }
            }
            Err(_) => {
                // Rule 1 missing doesn't prove the group is empty (someone may have deleted it by
                // hand), so check properly.
                match group_rule_names(&rules) {
                    Ok(names) if names.is_empty() => Firewall::Absent,
                    Ok(_) => Firewall::Present { fingerprint: None },
                    Err(_) => Firewall::Unknown,
                }
            }
        }
    }
}

/// Names of every rule in our group.
///
/// # Safety
/// COM must be initialized on this thread.
unsafe fn group_rule_names(rules: &INetFwRules) -> windows::core::Result<Vec<String>> {
    let mut names = Vec::new();
    let enumerator: IEnumVARIANT = unsafe { rules._NewEnum()? }.cast()?;
    loop {
        let mut item = [VARIANT::default()];
        let mut fetched = 0u32;
        let hr = unsafe { enumerator.Next(&mut item, &mut fetched) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        // SAFETY: Next filled in one VARIANT; we read it as the type it says it is, then clear it.
        unsafe {
            let inner = &item[0].Anonymous.Anonymous;
            if inner.vt == VT_DISPATCH {
                let dispatch: &Option<IDispatch> = &inner.Anonymous.pdispVal;
                if let Some(rule) = dispatch.as_ref().and_then(|d| d.cast::<INetFwRule>().ok())
                    && rule.Grouping().map(|g| g == GROUP).unwrap_or(false)
                    && let Ok(name) = rule.Name()
                {
                    names.push(name.display().to_string());
                }
            }
            let _ = VariantClear(&mut item[0]);
        }
    }
    Ok(names)
}

/// Removes every rule in our group. Returns how many were removed.
pub fn remove_all() -> Result<usize, String> {
    let _com = ComGuard::new();
    let policy = policy().map_err(err)?;
    // SAFETY: COM calls on valid interface pointers.
    unsafe {
        let rules = policy.Rules().map_err(err)?;
        remove_in(&rules)
    }
}

/// # Safety
/// COM must be initialized on this thread.
unsafe fn remove_in(rules: &INetFwRules) -> Result<usize, String> {
    let names = unsafe { group_rule_names(rules) }.map_err(err)?;
    let mut removed = 0;
    for name in &names {
        let bstr = BSTR::from(name.as_str());
        // Remove takes the first rule with the name; names repeat if rules were copied by hand.
        while unsafe { rules.Item(&bstr) }.is_ok_and(|r| unsafe { r.Grouping() }.map(|g| g == GROUP).unwrap_or(false)) {
            unsafe { rules.Remove(&bstr) }.map_err(err)?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Replaces our rules: one set per game executable, blocking UDP game ports to `cidrs`.
/// On failure no rules of ours are left behind.
pub fn replace(exes: &[PathBuf], cidrs: &[String], fingerprint: &str) -> Result<usize, String> {
    if exes.is_empty() || cidrs.is_empty() {
        return Err("nothing to block".into());
    }
    let _com = ComGuard::new();
    let policy = policy().map_err(err)?;
    // SAFETY: COM calls on valid interface pointers.
    unsafe {
        let rules = policy.Rules().map_err(err)?;
        remove_in(&rules)?;
        let mut n = 0;
        let mut result = Ok(());
        'exes: for exe in exes {
            let exe = program_path(exe);
            for chunk in cidrs.chunks(CHUNK) {
                result = add_rules(&rules, &exe, chunk, fingerprint, &mut n);
                if result.is_err() {
                    break 'exes;
                }
            }
        }
        match result {
            Ok(()) => {
                log::info!("firewall: {n} rules for {} programs and {} address ranges", exes.len(), cidrs.len());
                Ok(n)
            }
            Err(e) => {
                let raw = exes[0].to_string_lossy().into_owned();
                probe(&rules, &program_path(&exes[0]), &raw, &cidrs[..cidrs.len().min(9)], fingerprint);
                let _ = remove_in(&rules);
                Err(e)
            }
        }
    }
}

/// The program path as the firewall wants it: the file's real path with its on-disk spelling
/// (Steam's registry gives `c:/program files (x86)/steam`), `\` separators, no `\\?\` prefix.
fn program_path(exe: &std::path::Path) -> String {
    let full = std::fs::canonicalize(exe).or_else(|_| std::path::absolute(exe)).unwrap_or_else(|_| exe.to_path_buf());
    let text = full.to_string_lossy().replace('/', "\\");
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    text.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(text)
}

/// After Windows refuses a rule: adds throwaway variants of it, one field changed each, and logs
/// which ones Windows accepts. They block only documentation addresses (RFC 5737, never routed)
/// and each is removed straight away.
///
/// # Safety
/// `rules` must be a valid interface pointer on a thread with COM initialized.
unsafe fn probe(rules: &INetFwRules, exe: &str, raw_exe: &str, refused: &[String], fingerprint: &str) {
    const TEST_NET: &str = "192.0.2.0/24,198.51.100.0/24";
    let notepad = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + r"\System32\notepad.exe";
    let refused = refused.join(",");
    // What it tests, program, with group, with description, addresses, enabled.
    type Variant<'a> = (&'a str, Option<&'a str>, bool, bool, &'a str, bool);
    let variants: [Variant; 8] = [
        ("as built, test addresses", Some(exe), true, true, TEST_NET, true),
        ("the path as Steam gives it", Some(raw_exe), true, true, TEST_NET, true),
        ("no program", None, true, true, TEST_NET, true),
        ("notepad as the program", Some(notepad.as_str()), true, true, TEST_NET, true),
        ("no group", Some(exe), false, true, TEST_NET, true),
        ("no description", Some(exe), true, false, TEST_NET, true),
        ("the refused addresses", Some(exe), true, true, refused.as_str(), true),
        ("disabled", Some(exe), true, true, TEST_NET, false),
    ];
    log::info!("firewall: probing why the rule was refused (program {exe})");
    for (i, (label, app, group, description, addrs, enabled)) in variants.into_iter().enumerate() {
        let name = format!("{GROUP} probe {i}");
        // SAFETY: COM calls on valid interface pointers (the caller's contract).
        let result = unsafe {
            (|| -> windows::core::Result<()> {
                let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
                rule.SetName(&BSTR::from(name.as_str()))?;
                if description {
                    rule.SetDescription(&BSTR::from(rule_description(fingerprint)))?;
                }
                if group {
                    rule.SetGrouping(&BSTR::from(GROUP))?;
                }
                if let Some(app) = app {
                    rule.SetApplicationName(&BSTR::from(app))?;
                }
                rule.SetProtocol(NET_FW_IP_PROTOCOL_UDP.0)?;
                rule.SetRemotePorts(&BSTR::from(PORTS))?;
                rule.SetRemoteAddresses(&BSTR::from(addrs))?;
                rule.SetDirection(NET_FW_RULE_DIR_OUT)?;
                rule.SetAction(NET_FW_ACTION_BLOCK)?;
                rule.SetProfiles(NET_FW_PROFILE2_ALL.0)?;
                rule.SetEnabled(if enabled { VARIANT_TRUE } else { VARIANT_FALSE })?;
                rules.Add(&rule)
            })()
        };
        // SAFETY: as above. Removing a name that was never added fails harmlessly.
        let _ = unsafe { rules.Remove(&BSTR::from(name.as_str())) };
        match result {
            Ok(()) => log::info!("firewall probe {i} ({label}): accepted"),
            Err(e) => log::info!("firewall probe {i} ({label}): {}", err(e)),
        }
    }
}

/// Adds one rule for `addrs`, splitting it in half (recursively) while Windows refuses it.
///
/// # Safety
/// `rules` must be a valid interface pointer on a thread with COM initialized.
unsafe fn add_rules(
    rules: &INetFwRules,
    exe: &str,
    addrs: &[String],
    fingerprint: &str,
    n: &mut usize,
) -> Result<(), String> {
    let joined = addrs.join(",");
    // SAFETY: COM calls on valid interface pointers (the caller's contract).
    let added = unsafe {
        (|| -> windows::core::Result<()> {
            let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
            rule.SetName(&BSTR::from(rule_name(*n + 1)))?;
            rule.SetDescription(&BSTR::from(rule_description(fingerprint)))?;
            rule.SetGrouping(&BSTR::from(GROUP))?;
            rule.SetApplicationName(&BSTR::from(exe))?;
            rule.SetProtocol(NET_FW_IP_PROTOCOL_UDP.0)?;
            rule.SetRemotePorts(&BSTR::from(PORTS))?;
            rule.SetRemoteAddresses(&BSTR::from(joined.as_str()))?;
            rule.SetDirection(NET_FW_RULE_DIR_OUT)?;
            rule.SetAction(NET_FW_ACTION_BLOCK)?;
            rule.SetProfiles(NET_FW_PROFILE2_ALL.0)?;
            rule.SetEnabled(VARIANT_TRUE)?;
            rules.Add(&rule)
        })()
    };
    match added {
        Ok(()) => {
            *n += 1;
            Ok(())
        }
        Err(e) if addrs.len() > MIN_CHUNK => {
            log::info!(
                "firewall: a rule with {} addresses ({} characters) was refused, splitting it: {}",
                addrs.len(),
                joined.len(),
                err(e.clone())
            );
            let (a, b) = addrs.split_at(addrs.len() / 2);
            // SAFETY: as above.
            unsafe {
                add_rules(rules, exe, a, fingerprint, n)?;
                add_rules(rules, exe, b, fingerprint, n)
            }
        }
        Err(e) => Err(format!("rule {} ({} addresses, program {exe}): {}", *n + 1, addrs.len(), err(e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_paths_take_the_spelling_on_disk() {
        let dir = std::env::temp_dir().join("MyC-Case-Test");
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("Game.exe");
        std::fs::write(&file, b"").expect("file");
        let lower = std::path::PathBuf::from(file.to_string_lossy().to_lowercase());
        let got = program_path(&lower);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(got.ends_with(r"\MyC-Case-Test\Game.exe"), "{got}");
        assert!(!got.starts_with(r"\\?\"), "{got}");
    }

    #[test]
    fn program_paths_are_plain_windows_paths() {
        use std::path::Path;
        assert_eq!(
            program_path(Path::new(r"c:/program files (x86)/steam\steamapps\x.exe")),
            r"c:\program files (x86)\steam\steamapps\x.exe"
        );
        assert_eq!(program_path(Path::new(r"\\?\D:\Games\x.exe")), r"D:\Games\x.exe");
    }

    #[test]
    fn descriptions_never_hold_the_field_separator() {
        let fp = myc_core::plan::Plan::new(&["eu-west-2".to_owned()], true, myc_core::regions::Catalog::get())
            .expect("plan")
            .fingerprint();
        let description = rule_description(&fp);
        assert!(!description.contains('|'));
        assert_eq!(description_fingerprint(&description), Some(fp));
        assert_eq!(description_fingerprint("Blocks DBD game-server UDP traffic to unchosen AWS regions."), None);
    }
}
