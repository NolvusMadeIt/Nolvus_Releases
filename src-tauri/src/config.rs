//! Build-time settings. Change these before a release build.

/// The Nolvus Access site (the Vercel app). No trailing slash.
pub const API_BASE: &str = match option_env!("NOLVUS_API_BASE") {
    Some(v) => v,
    None => "https://nolvusaddons.vercel.app",
};

/// Ed25519 PUBLIC key (hex, 32 bytes) of the Nolvus package key. Release manifests must be
/// signed with the matching private key, which stays offline on the Nolvus PC.
pub const PACKAGE_PUBKEY_HEX: &str = match option_env!("NOLVUS_PACKAGE_PUBKEY") {
    Some(v) => v,
    None => "b807ffb0c89df26b78fc9f69a810b4c010d5a164f2a5720ee08dc48a556fdeb4",
};

/// Only folders with these prefixes may be written into Interface\AddOns.
pub const ADDON_PREFIXES: &[&str] = &["Nolvus_", "NolvusQuests"];

/// The main addon folder: NolvusQuests in current builds, Nolvus_Guides in older ones.
pub const MAIN_FOLDERS: &[&str] = &["NolvusQuests", "Nolvus_Guides"];

/// The folders of the older addon, removed when NolvusQuests is installed.
pub const LEGACY_PREFIX: &str = "Nolvus_";

/// The file and line the addon reads the license from (Core/Leveling.lua reads NolvusModuleQueue.license).
pub const SLOT_FILE: &str = "Nolvus_Guides/Core/LevelingGuides.lua";
pub const SLOT_PREFIX: &str = "do local Q = NolvusModuleQueue or {}; NolvusModuleQueue = Q; Q.license = ";

/// The line in SLOT_FILE that hands the list of waiting updates to the addon (the addon reads NolvusModuleQueue.updates).
pub const UPDATES_PREFIX: &str = "do local Q = NolvusModuleQueue or {}; NolvusModuleQueue = Q; Q.updates = ";

/// The line in SLOT_FILE with the credits (testers and top contributors) from the site.
pub const CREDITS_PREFIX: &str = "do local Q = NolvusModuleQueue or {}; NolvusModuleQueue = Q; Q.credits = ";

/// Games whose addon gets the list of waiting updates written into it.
pub const UPDATE_LIST_GAMES: &[&str] = &["forever"];

/// Largest zip the launcher will accept.
pub const MAX_ZIP_BYTES: u64 = 300 * 1024 * 1024;


/// The file and line the addon reads launcher-installed account-locked guides from (Core/Import.lua reads NolvusModuleQueue.lockedGuides).
pub const INSTALLED_GUIDES_FILE: &str = "Nolvus_Guides/Core/InstalledGuides.lua";
pub const INSTALLED_GUIDES_PREFIX: &str = "do local Q = NolvusModuleQueue or {}; NolvusModuleQueue = Q; Q.lockedGuides = ";
