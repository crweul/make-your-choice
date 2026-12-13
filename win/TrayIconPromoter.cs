using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace MakeYourChoice
{
    /// <summary>
    /// On Windows 11, newly created system tray icons start hidden inside the taskbar overflow
    /// chevron unless promoted in HKCU\Control Panel\NotifyIconSettings\&lt;id&gt;\IsPromoted.
    /// This helper promotes Make Your Choice's own tray icon on first sight (when IsPromoted is
    /// absent) so the live status bubble is visible right away, while strictly respecting an
    /// explicit user override (IsPromoted == 0). No-op on Windows 10 or if the key doesn't exist.
    /// </summary>
    internal static class TrayIconPromoter
    {
        private const string NotifyIconSettingsKey = @"Control Panel\NotifyIconSettings";

        [DllImport("shell32.dll")]
        private static extern int SHGetKnownFolderPath(
            [MarshalAs(UnmanagedType.LPStruct)] Guid rfid,
            uint dwFlags,
            IntPtr hToken,
            out IntPtr ppszPath);

        /// <summary>
        /// Promote only when Windows has not recorded an explicit preference yet (missing value).
        /// Never overwrite 0 (user explicitly hid the icon) or rewrite 1 (already visible).
        /// </summary>
        internal static bool ShouldPromote(object existingIsPromotedValue) => existingIsPromotedValue == null;

        /// <summary>
        /// Compare an Explorer-recorded ExecutablePath (which may start with a Known Folder GUID
        /// like "{6D809377-6AF0-444B-8957-A3773F02200E}\...") against the current executable path.
        /// </summary>
        internal static bool PathsMatch(
            string recordedPath,
            string currentExePath,
            Func<Guid, string> resolveKnownFolder = null)
        {
            if (string.IsNullOrWhiteSpace(recordedPath) || string.IsNullOrWhiteSpace(currentExePath))
                return false;

            string expanded = ExpandKnownFolderPrefix(recordedPath.Trim(), resolveKnownFolder ?? ResolveKnownFolderPath);
            if (string.IsNullOrWhiteSpace(expanded))
                return false;

            try
            {
                string a = Path.GetFullPath(expanded).TrimEnd('\\', '/');
                string b = Path.GetFullPath(currentExePath.Trim()).TrimEnd('\\', '/');
                return string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
            }
            catch
            {
                return string.Equals(expanded.Trim(), currentExePath.Trim(), StringComparison.OrdinalIgnoreCase);
            }
        }

        internal static string ExpandKnownFolderPrefix(string path, Func<Guid, string> resolveKnownFolder)
        {
            if (string.IsNullOrEmpty(path) || path[0] != '{')
                return path;

            int close = path.IndexOf('}');
            if (close < 36)
                return path;

            string guidText = path.Substring(1, close - 1);
            if (!Guid.TryParse(guidText, out var folderId))
                return path;

            string folderPath = resolveKnownFolder?.Invoke(folderId);
            if (string.IsNullOrWhiteSpace(folderPath))
                return path;

            string rest = path.Substring(close + 1).TrimStart('\\', '/');
            return string.IsNullOrEmpty(rest) ? folderPath : Path.Combine(folderPath, rest);
        }

        private static string ResolveKnownFolderPath(Guid folderId)
        {
            IntPtr ptr = IntPtr.Zero;
            try
            {
                int hr = SHGetKnownFolderPath(folderId, 0, IntPtr.Zero, out ptr);
                return hr == 0 && ptr != IntPtr.Zero ? Marshal.PtrToStringUni(ptr) : null;
            }
            catch
            {
                return null;
            }
            finally
            {
                if (ptr != IntPtr.Zero)
                    Marshal.FreeCoTaskMem(ptr);
            }
        }

        private static string CurrentExePath()
        {
            try
            {
                if (!string.IsNullOrWhiteSpace(Environment.ProcessPath))
                    return Environment.ProcessPath;
                using var proc = Process.GetCurrentProcess();
                return proc.MainModule?.FileName;
            }
            catch
            {
                return null;
            }
        }

        /// <summary>
        /// Inspect HKCU\Control Panel\NotifyIconSettings for the current executable and set
        /// IsPromoted = 1 if absent. Returns true once at least one matching entry was found
        /// (whether newly promoted or already configured by the user), or false if Explorer has
        /// not registered this executable yet (or on Windows 10 where the key does not exist).
        /// </summary>
        internal static bool TryPromoteCurrentProcess()
        {
            string exePath = CurrentExePath();
            if (string.IsNullOrWhiteSpace(exePath))
                return false;

            try
            {
                using var root = Registry.CurrentUser.OpenSubKey(NotifyIconSettingsKey, writable: false);
                if (root == null)
                    return false;

                bool foundAny = false;
                foreach (var subName in root.GetSubKeyNames())
                {
                    try
                    {
                        using var readSub = root.OpenSubKey(subName, writable: false);
                        var recorded = readSub?.GetValue("ExecutablePath") as string;
                        if (!PathsMatch(recorded, exePath))
                            continue;

                        foundAny = true;
                        if (!ShouldPromote(readSub.GetValue("IsPromoted")))
                            continue;

                        using var writeSub = Registry.CurrentUser.OpenSubKey($@"{NotifyIconSettingsKey}\{subName}", writable: true);
                        writeSub?.SetValue("IsPromoted", 1, RegistryValueKind.DWord);
                    }
                    catch
                    {
                        // Best effort per entry: never interfere with startup.
                    }
                }
                return foundAny;
            }
            catch
            {
                return false;
            }
        }
    }
}
