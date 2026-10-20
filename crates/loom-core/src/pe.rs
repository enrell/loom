//! Reading Windows executables: the file version of a game executable, and
//! the version data a Skyrim Script Extender plugin exports.
//!
//! Both are what the game and the extender look at before they run anything,
//! so Loom can say "this DLL won't load" without starting the game (a
//! start-up that takes minutes through the virtual file system).

use std::path::Path;

use goblin::pe::PE;

use crate::runtime::Version;

/// `VS_FIXEDFILEINFO.dwSignature`.
const FIXED_FILE_INFO: u32 = 0xFEEF_04BD;

/// The file version in the executable's version resource (`1.6.1179.0`).
pub fn file_version(path: &Path) -> Option<Version> {
    let bytes = std::fs::read(path).ok()?;
    version_of(&bytes)
}

fn version_of(bytes: &[u8]) -> Option<Version> {
    // Search the resource section only: the signature bytes could be anywhere.
    let range = PE::parse(bytes)
        .ok()
        .and_then(|pe| {
            pe.sections.iter().find(|s| s.name().is_ok_and(|n| n == ".rsrc")).map(|s| {
                let start = s.pointer_to_raw_data as usize;
                start..(start + s.size_of_raw_data as usize).min(bytes.len())
            })
        })
        .unwrap_or(0..bytes.len());
    let hay = bytes.get(range)?;
    let sig = FIXED_FILE_INFO.to_le_bytes();
    let at = hay.windows(4).position(|w| w == sig)?;
    let ms = u32::from_le_bytes(hay.get(at + 8..at + 12)?.try_into().ok()?);
    let ls = u32::from_le_bytes(hay.get(at + 12..at + 16)?.try_into().ok()?);
    Some(Version { major: ms >> 16, minor: ms & 0xFFFF, build: ls >> 16, revision: ls & 0xFFFF })
}

// ------------------------------------------------------------------ SKSE

/// `SKSEPluginVersionData.versionIndependence`: loads on any runtime that has
/// an Address Library database.
pub const SKSE_ADDRESS_LIBRARY: u32 = 1 << 0;
/// `versionIndependence`: finds what it needs by signature scanning.
pub const SKSE_SIGNATURES: u32 = 1 << 1;

/// What an SKSE plugin DLL declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SksePlugin {
    /// Exports `SKSEPlugin_Version` (the only form current runtimes load).
    Versioned(SkseVersionData),
    /// Only the old `SKSEPlugin_Query`: built for 1.5.97 and nothing newer.
    QueryOnly,
    /// Neither: not an SKSE plugin (or not a readable DLL).
    NotAPlugin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkseVersionData {
    pub data_version: u32,
    pub plugin_version: u32,
    pub name: String,
    pub author: String,
    pub version_independence: u32,
    /// The exact runtimes it was built for. Empty for version-independent
    /// plugins, whose list the extender ignores.
    pub compatible: Vec<Version>,
    /// The oldest script extender it needs, packed like a runtime version
    /// (`2.2.6` is `0x02020060`); 0 when it does not say.
    pub se_version_required: u32,
}

/// Size of `SKSEPluginVersionData`.
const SKSE_DATA_SIZE: usize = 848;

/// `MAKE_EXE_VERSION_EX`: major<<24 | minor<<16 | build<<4 | sub.
fn unpack_exe_version(v: u32) -> Version {
    Version { major: v >> 24, minor: (v >> 16) & 0xFF, build: (v >> 4) & 0xFFF, revision: v & 0xF }
}

fn c_string(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

/// Reads an SKSE plugin's exports and version data.
pub fn skse_plugin(path: &Path) -> std::io::Result<SksePlugin> {
    Ok(skse_plugin_from(&std::fs::read(path)?))
}

fn skse_plugin_from(bytes: &[u8]) -> SksePlugin {
    let Ok(pe) = PE::parse(bytes) else { return SksePlugin::NotAPlugin };
    let export = |name: &str| pe.exports.iter().find(|e| e.name == Some(name));
    if let Some(e) = export("SKSEPlugin_Version") {
        let data = e.offset.and_then(|o| bytes.get(o..o + SKSE_DATA_SIZE));
        let Some(d) = data else { return SksePlugin::NotAPlugin };
        let u32_at = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().expect("4 bytes"));
        let independence = u32_at(776);
        let compatible = if independence & (SKSE_ADDRESS_LIBRARY | SKSE_SIGNATURES) != 0 {
            Vec::new()
        } else {
            (0..16).map(|i| u32_at(780 + i * 4)).take_while(|&v| v != 0).map(unpack_exe_version).collect()
        };
        return SksePlugin::Versioned(SkseVersionData {
            data_version: u32_at(0),
            plugin_version: u32_at(4),
            name: c_string(&d[8..264]),
            author: c_string(&d[264..520]),
            version_independence: independence,
            compatible,
            se_version_required: u32_at(844),
        });
    }
    if export("SKSEPlugin_Query").is_some() { SksePlugin::QueryOnly } else { SksePlugin::NotAPlugin }
}

/// The packed script extender version (`2.2.6` is `0x02020060`) of a loader
/// whose file version is `0.2.2.6`.
pub fn packed_skse_version(loader: Version) -> u32 {
    (loader.minor << 24) | (loader.build << 16) | (loader.revision << 4)
}

fn show_skse(v: u32) -> String {
    format!("{}.{}.{}", v >> 24, (v >> 16) & 0xFF, (v >> 4) & 0xFFF)
}

/// Why SKSE would refuse a plugin on `runtime` (with the extender `installed`,
/// packed, when known), or `None` when it loads.
pub fn skse_incompatibility(plugin: &SksePlugin, runtime: Version, installed: Option<u32>) -> Option<String> {
    match plugin {
        SksePlugin::NotAPlugin => None,
        SksePlugin::QueryOnly => Some(format!(
            "it only exports SKSEPlugin_Query (built for 1.5.97); the game is {runtime}, which loads plugins with SKSEPlugin_Version"
        )),
        SksePlugin::Versioned(d) => {
            if let Some(have) = installed
                && d.se_version_required > have
            {
                return Some(format!(
                    "it needs script extender {} or newer and {} is installed",
                    show_skse(d.se_version_required),
                    show_skse(have)
                ));
            }
            if d.version_independence & (SKSE_ADDRESS_LIBRARY | SKSE_SIGNATURES) != 0 {
                return None;
            }
            if d.compatible.is_empty() {
                return Some("it declares no compatible game version".into());
            }
            let wanted = |v: &Version| v.major == runtime.major && v.minor == runtime.minor && v.build == runtime.build;
            if d.compatible.iter().any(wanted) {
                None
            } else {
                let built: Vec<String> =
                    d.compatible.iter().map(|v| format!("{}.{}.{}", v.major, v.minor, v.build)).collect();
                Some(format!("it is built for {} and the game is {runtime}", built.join(", ")))
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    /// Writes section header `i` of the test executable.
    fn put_section(b: &mut [u8], sect: usize, i: usize, name: [u8; 8], rva: u32, raw: u32) {
        let o = sect + i * 40;
        b[o..o + 8].copy_from_slice(&name);
        b[o + 8..o + 12].copy_from_slice(&0x200u32.to_le_bytes());
        b[o + 12..o + 16].copy_from_slice(&rva.to_le_bytes());
        b[o + 16..o + 20].copy_from_slice(&0x200u32.to_le_bytes());
        b[o + 20..o + 24].copy_from_slice(&raw.to_le_bytes());
    }

    /// A minimal PE32+ with one `.rsrc` section holding a VS_FIXEDFILEINFO,
    /// optionally exporting `SKSEPlugin_Version` with the given data.
    pub(crate) fn fake_pe(version: Option<(u32, u32)>, skse: Option<&[u8]>) -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[0..2].copy_from_slice(b"MZ");
        b[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        let pe = 0x80;
        b[pe..pe + 4].copy_from_slice(b"PE\0\0");
        let coff = pe + 4;
        b[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes()); // machine
        let sections: usize = if skse.is_some() { 2 } else { 1 };
        b[coff + 2..coff + 4].copy_from_slice(&(sections as u16).to_le_bytes());
        let opt_size = 240u16;
        b[coff + 16..coff + 18].copy_from_slice(&opt_size.to_le_bytes());
        b[coff + 18..coff + 20].copy_from_slice(&0x2022u16.to_le_bytes()); // dll, executable
        let opt = coff + 20;
        b[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes()); // PE32+
        b[opt + 24..opt + 32].copy_from_slice(&0x1_8000_0000u64.to_le_bytes()); // image base
        b[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes()); // section alignment
        b[opt + 36..opt + 40].copy_from_slice(&0x200u32.to_le_bytes()); // file alignment
        b[opt + 56..opt + 60].copy_from_slice(&0x4000u32.to_le_bytes()); // size of image
        b[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes()); // size of headers
        b[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // number of rva and sizes
        // data directory 0 = exports
        let sect = opt + opt_size as usize;
        put_section(&mut b, sect, 0, *b".rsrc\0\0\0", 0x1000, 0x200);
        if let Some((ms, ls)) = version {
            b[0x210..0x214].copy_from_slice(&FIXED_FILE_INFO.to_le_bytes());
            b[0x218..0x21C].copy_from_slice(&ms.to_le_bytes());
            b[0x21C..0x220].copy_from_slice(&ls.to_le_bytes());
        }
        if let Some(data) = skse {
            // .rdata: rva 0x2000 raw 0x400: export directory, tables, name, data.
            put_section(&mut b, sect, 1, *b".rdata\0\0", 0x2000, 0x400);
            b.resize(0x400 + 0x200 + data.len(), 0);
            let exp_dir = opt + 112; // data directory 0
            b[exp_dir..exp_dir + 4].copy_from_slice(&0x2000u32.to_le_bytes());
            b[exp_dir + 4..exp_dir + 8].copy_from_slice(&0x100u32.to_le_bytes());
            let base = 0x400;
            let w32 = |b: &mut Vec<u8>, o: usize, v: u32| b[base + o..base + o + 4].copy_from_slice(&v.to_le_bytes());
            w32(&mut b, 12, 0x2000 + 0x80); // name of the dll
            w32(&mut b, 16, 1); // ordinal base
            w32(&mut b, 20, 1); // address table entries
            w32(&mut b, 24, 1); // name pointers
            w32(&mut b, 28, 0x2000 + 0x40); // address table rva
            w32(&mut b, 32, 0x2000 + 0x50); // name pointer table rva
            w32(&mut b, 36, 0x2000 + 0x60); // ordinal table rva
            w32(&mut b, 0x40, 0x2000 + 0x100); // function rva -> the data
            w32(&mut b, 0x50, 0x2000 + 0x90); // name rva
            b[base + 0x60..base + 0x62].copy_from_slice(&0u16.to_le_bytes());
            b[base + 0x80..base + 0x80 + 9].copy_from_slice(b"fake.dll\0");
            b[base + 0x90..base + 0x90 + 19].copy_from_slice(b"SKSEPlugin_Version\0");
            b[base + 0x100..base + 0x100 + data.len()].copy_from_slice(data);
        }
        b
    }

    pub(crate) fn skse_data(independence: u32, compatible: &[u32]) -> Vec<u8> {
        let mut d = vec![0u8; SKSE_DATA_SIZE];
        d[0..4].copy_from_slice(&1u32.to_le_bytes());
        d[4..8].copy_from_slice(&7u32.to_le_bytes());
        d[8..8 + 6].copy_from_slice(b"MyMod\0");
        d[264..264 + 5].copy_from_slice(b"Me me");
        d[776..780].copy_from_slice(&independence.to_le_bytes());
        for (i, c) in compatible.iter().enumerate() {
            d[780 + i * 4..784 + i * 4].copy_from_slice(&c.to_le_bytes());
        }
        d
    }

    /// `MAKE_EXE_VERSION_EX(1, 6, 1170, 0)`.
    pub(crate) const V_1170: u32 = (1 << 24) | (6 << 16) | (1170 << 4);
    pub(crate) const V_1179: u32 = (1 << 24) | (6 << 16) | (1179 << 4);
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn reads_the_file_version() {
        let pe = fake_pe(Some((0x0001_0006, 0x049B_0000)), None);
        assert_eq!(version_of(&pe), Some(Version::new(1, 6, 1179)));
        assert_eq!(version_of(&fake_pe(None, None)), None);
        assert_eq!(version_of(b"not an exe"), None);
    }

    #[test]
    fn reads_skse_version_data() {
        let pe = fake_pe(None, Some(&skse_data(0, &[V_1170])));
        let SksePlugin::Versioned(d) = skse_plugin_from(&pe) else { panic!("not versioned") };
        assert_eq!((d.data_version, d.plugin_version), (1, 7));
        assert_eq!((d.name.as_str(), d.author.as_str()), ("MyMod", "Me me"));
        assert_eq!(d.compatible, [Version::new(1, 6, 1170)]);
    }

    #[test]
    fn an_extender_that_is_too_old_is_reported() {
        let mut data = skse_data(SKSE_ADDRESS_LIBRARY, &[]);
        data[844..848].copy_from_slice(&0x0202_0050u32.to_le_bytes()); // 2.2.5
        let plugin = skse_plugin_from(&fake_pe(None, Some(&data)));
        let rt = Version::new(1, 6, 1179);
        let old = packed_skse_version(Version { major: 0, minor: 2, build: 2, revision: 4 });
        let current = packed_skse_version(Version { major: 0, minor: 2, build: 2, revision: 6 });
        let why = skse_incompatibility(&plugin, rt, Some(old)).unwrap();
        assert!(why.contains("2.2.5") && why.contains("2.2.4"), "{why}");
        assert_eq!(skse_incompatibility(&plugin, rt, Some(current)), None);
        assert_eq!(skse_incompatibility(&plugin, rt, None), None);
    }

    #[test]
    fn compatibility_rules() {
        let rt = Version::new(1, 6, 1179);
        let versioned = |ind, c: &[u32]| skse_plugin_from(&fake_pe(None, Some(&skse_data(ind, c))));
        assert_eq!(skse_incompatibility(&versioned(SKSE_ADDRESS_LIBRARY, &[]), rt, None), None);
        assert_eq!(skse_incompatibility(&versioned(SKSE_SIGNATURES, &[]), rt, None), None);
        assert_eq!(skse_incompatibility(&versioned(0, &[V_1179]), rt, None), None);
        let wrong = skse_incompatibility(&versioned(0, &[V_1170]), rt, None).unwrap();
        assert!(wrong.contains("1.6.1170") && wrong.contains("1.6.1179"), "{wrong}");
        assert!(skse_incompatibility(&versioned(0, &[]), rt, None).unwrap().contains("no compatible"));
        assert_eq!(skse_incompatibility(&SksePlugin::NotAPlugin, rt, None), None);
        assert!(skse_incompatibility(&SksePlugin::QueryOnly, rt, None).unwrap().contains("SKSEPlugin_Query"));
        assert_eq!(skse_plugin_from(b"garbage"), SksePlugin::NotAPlugin);
    }
}
