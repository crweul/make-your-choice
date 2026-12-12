using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace MakeYourChoice
{
    /// <summary>
    /// Locates the Dead by Daylight executables under a user-chosen game folder.
    ///
    /// DBD ships under a different binary name per storefront, and a player can have more than one
    /// installed. The hard region lock is scoped per-executable (Windows Firewall's -Program takes one
    /// full path — no bare names, no wildcards), so every build present must be found: missing one
    /// leaves it unblocked while the UI still reports "locked".
    ///
    /// We search by FILE NAME rather than a fixed relative path, so we don't have to know each
    /// storefront's folder layout (Binaries\Win64 vs Binaries\WinGDK).
    /// </summary>
    public static class GameInstalls
    {
        public static readonly string[] ExeNames =
        {
            "DeadByDaylight-Win64-Shipping.exe",  // Steam
            "DeadByDaylight-EGS-Shipping.exe",    // Epic Games (also Heroic/Rare/Legendary)
            "DeadByDaylight-WinGDK-Shipping.exe", // Windows Store
        };

        // How deep the fallback walk goes below the chosen folder. Enough for a launcher root that
        // nests the install a few levels down, while stopping a drive root turning into a disk scan.
        private const int MaxDepth = 6;

        /// <summary>
        /// Every DBD executable found under <paramref name="root"/>, which may be an install folder or
        /// a direct path to an .exe. Empty when none are found (the caller then falls back to an
        /// unscoped block). Never throws — an unreadable folder just yields fewer results.
        /// </summary>
        public static List<string> Find(string root)
        {
            var found = new List<string>();
            root = root?.Trim();
            if (string.IsNullOrEmpty(root)) return found;

            try
            {
                // The user may point directly at the exe rather than the install folder.
                if (root.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                {
                    if (File.Exists(root)) found.Add(root);
                    return found;
                }
                if (!Directory.Exists(root)) return found;

                // Fast path: the standard Unreal layout, so the common case costs a handful of
                // File.Exists calls instead of walking the tree.
                foreach (var subDir in new[] { "Win64", "WinGDK" })
                    foreach (var name in ExeNames)
                        AddIfPresent(found, Path.Combine(root, "DeadByDaylight", "Binaries", subDir, name));
                if (found.Count > 0) return found;

                // Fallback: bounded walk for non-standard layouts (and for when the user picks a
                // parent folder). Depth-capped, and unreadable directories are skipped rather than
                // aborting the search — WindowsApps and reparse points are ACL-locked.
                foreach (var dir in EnumerateDirsBounded(root, MaxDepth))
                    foreach (var name in ExeNames)
                        AddIfPresent(found, Path.Combine(dir, name));
            }
            catch { /* best-effort: no scoping is handled by the caller */ }

            return found;
        }

        /// <summary>
        /// Every DBD executable for <paramref name="configuredPath"/> when the user set one; otherwise
        /// (or when it holds none) every executable in the installs found automatically. The game
        /// folder setting is optional: Enforced mode only needs the executables, and Steam and Epic
        /// installs can be located without asking.
        /// </summary>
        public static List<string> FindWithAutoDetect(string configuredPath)
        {
            var found = Find(configuredPath);
            if (found.Count > 0) return found;
            foreach (var root in AutoDetectInstallRoots())
                foreach (var exe in Find(root))
                    AddIfPresent(found, exe);
            return found;
        }

        /// <summary>
        /// True when <paramref name="path"/> can be used as the game folder setting: an install root
        /// (holds DeadByDaylight\), a folder with a DBD executable under it, or one of the
        /// executables itself. Steam names the root "Dead by Daylight" and Epic "DeadByDaylight".
        /// </summary>
        public static bool IsUsableGamePath(string path)
        {
            path = path?.Trim();
            if (string.IsNullOrEmpty(path)) return false;
            try
            {
                if (Find(path).Count > 0) return true;
                return Directory.Exists(path) && LooksLikeInstallRoot(path);
            }
            catch
            {
                return false;
            }
        }

        /// <summary>
        /// The configured install root, or the first automatically detected one. Null when neither is
        /// available. Used by the content features (custom splash art, skip trailer).
        /// </summary>
        public static string ResolveInstallRootOrDetect(string configuredPath) =>
            ResolveInstallRoot(configuredPath) ?? AutoDetectInstallRoots().FirstOrDefault();

        /// <summary>
        /// Dead by Daylight install folders found from the Steam library list and the Epic Games
        /// Launcher manifests. Never throws; returns only folders that exist.
        /// </summary>
        public static List<string> AutoDetectInstallRoots()
        {
            var roots = new List<string>();
            void Add(string dir)
            {
                try
                {
                    if (string.IsNullOrWhiteSpace(dir)) return;
                    dir = Path.GetFullPath(dir.Trim());
                    if (!Directory.Exists(dir)) return;
                    if (roots.Any(r => string.Equals(r, dir, StringComparison.OrdinalIgnoreCase))) return;
                    roots.Add(dir);
                }
                catch { /* malformed path */ }
            }

            foreach (var library in SteamLibraryFolders())
                Add(Path.Combine(library, "steamapps", "common", "Dead by Daylight"));
            foreach (var location in EpicInstallLocations())
                Add(location);
            return roots;
        }

        // Steam keeps its library folders in <Steam>\steamapps\libraryfolders.vdf ("path" entries).
        private static IEnumerable<string> SteamLibraryFolders()
        {
            var steamRoots = new List<string>();
            try
            {
                using var user = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(@"Software\Valve\Steam");
                if (user?.GetValue("SteamPath") is string p) steamRoots.Add(p.Replace('/', '\\'));
            }
            catch { /* no Steam */ }
            try
            {
                using var machine = Microsoft.Win32.Registry.LocalMachine.OpenSubKey(@"SOFTWARE\WOW6432Node\Valve\Steam");
                if (machine?.GetValue("InstallPath") is string p) steamRoots.Add(p);
            }
            catch { /* no Steam */ }

            var libraries = new List<string>(steamRoots);
            foreach (var steam in steamRoots)
            {
                try
                {
                    var vdf = Path.Combine(steam, "steamapps", "libraryfolders.vdf");
                    if (!File.Exists(vdf)) continue;
                    libraries.AddRange(ParseSteamLibraryPaths(File.ReadAllText(vdf)));
                }
                catch { /* unreadable */ }
            }
            return libraries;
        }

        private static readonly Regex VdfPathEntry = new(@"""path""\s+""(?<path>(?:[^""\\]|\\.)*)""",
            RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

        /// <summary>The "path" values of a Steam libraryfolders.vdf, with VDF escapes undone.</summary>
        internal static List<string> ParseSteamLibraryPaths(string vdf)
        {
            var paths = new List<string>();
            if (string.IsNullOrEmpty(vdf)) return paths;
            foreach (Match m in VdfPathEntry.Matches(vdf))
                paths.Add(m.Groups["path"].Value.Replace(@"\\", @"\"));
            return paths;
        }

        // The Epic Games Launcher writes one JSON manifest (*.item) per installed game.
        private static IEnumerable<string> EpicInstallLocations()
        {
            var locations = new List<string>();
            try
            {
                var dir = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
                    "Epic", "EpicGamesLauncher", "Data", "Manifests");
                if (!Directory.Exists(dir)) return locations;
                foreach (var file in Directory.EnumerateFiles(dir, "*.item"))
                {
                    try
                    {
                        var location = ParseEpicManifestInstallLocation(File.ReadAllText(file));
                        if (location != null) locations.Add(location);
                    }
                    catch { /* unreadable manifest */ }
                }
            }
            catch { /* no Epic */ }
            return locations;
        }

        /// <summary>InstallLocation of an Epic manifest when it is Dead by Daylight, else null.</summary>
        internal static string ParseEpicManifestInstallLocation(string json)
        {
            try
            {
                using var doc = JsonDocument.Parse(json);
                var root = doc.RootElement;
                var name = root.TryGetProperty("DisplayName", out var dn) ? dn.GetString() : null;
                if (!string.Equals(name?.Trim(), "Dead by Daylight", StringComparison.OrdinalIgnoreCase)) return null;
                return root.TryGetProperty("InstallLocation", out var loc) ? loc.GetString() : null;
            }
            catch
            {
                return null;
            }
        }

        /// <summary>
        /// The install ROOT folder for <paramref name="gamePath"/> — the folder that directly contains
        /// <c>DeadByDaylight\</c> and <c>EasyAntiCheat\</c>. Null when it can't be determined.
        ///
        /// The game-path setting may hold either an install folder or a direct path to an executable
        /// (the only option for installs we can't browse to). The firewall only needs the executables,
        /// but the content features — custom splash art, skip trailer — build paths relative to the
        /// install root, so they must resolve it rather than using the raw setting.
        /// </summary>
        public static string ResolveInstallRoot(string gamePath)
        {
            gamePath = gamePath?.Trim();
            if (string.IsNullOrEmpty(gamePath)) return null;

            try
            {
                // A folder is already the root (this is the common case, and matches old behaviour).
                if (Directory.Exists(gamePath)) return gamePath;
                if (!File.Exists(gamePath)) return null;

                // A direct exe: climb out of Binaries\<Platform>\ looking for the install root. Walking
                // up rather than assuming a fixed depth keeps this working across storefront layouts.
                var dir = Path.GetDirectoryName(gamePath);
                for (int up = 0; up < 6 && !string.IsNullOrEmpty(dir); up++)
                {
                    if (LooksLikeInstallRoot(dir)) return dir;
                    dir = Path.GetDirectoryName(dir);
                }
            }
            catch { /* unreadable -> treated as not found */ }

            return null;
        }

        // The install root is the folder holding the game's content tree and the EAC folder — the two
        // things the content features write into.
        private static bool LooksLikeInstallRoot(string dir)
        {
            try
            {
                return Directory.Exists(Path.Combine(dir, "DeadByDaylight", "Content"))
                    || Directory.Exists(Path.Combine(dir, "EasyAntiCheat"));
            }
            catch { return false; }
        }

        private static void AddIfPresent(List<string> found, string candidate)
        {
            if (!File.Exists(candidate)) return;
            foreach (var existing in found)
                if (string.Equals(existing, candidate, StringComparison.OrdinalIgnoreCase)) return;
            found.Add(candidate);
        }

        // Breadth-first directory walk with a depth cap, skipping directories we can't read.
        private static IEnumerable<string> EnumerateDirsBounded(string root, int maxDepth)
        {
            var level = new List<string> { root };
            for (int depth = 0; depth <= maxDepth && level.Count > 0; depth++)
            {
                foreach (var dir in level) yield return dir;

                var next = new List<string>();
                foreach (var dir in level)
                {
                    try { next.AddRange(Directory.EnumerateDirectories(dir)); }
                    catch { /* unreadable (ACL / reparse point) -> skip this branch */ }
                }
                level = next;
            }
        }
    }
}
