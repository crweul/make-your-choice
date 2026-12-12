using System;
using System.Collections.Generic;

namespace MakeYourChoice
{
    /// <summary>
    /// Compares release tags such as "v2.9-b", "v2.8" and "v3.0".
    /// </summary>
    public static class ReleaseVersion
    {
        /// <summary>
        /// True when <paramref name="latest"/> is a newer release than <paramref name="current"/>.
        /// The update check used to treat any difference as an update, so a build newer than the
        /// latest published release (e.g. v3.0 while the latest release is v2.9-b) offered a
        /// "downgrade". Tags with equal numbers but a different suffix, and tags that can't be
        /// parsed, keep that old behaviour: any difference counts.
        /// </summary>
        public static bool IsNewer(string latest, string current)
        {
            if (string.IsNullOrWhiteSpace(latest)) return false;
            if (string.Equals(latest.Trim(), current?.Trim(), StringComparison.OrdinalIgnoreCase)) return false;
            if (!TryParse(latest, out var a, out var sa) || !TryParse(current, out var b, out var sb)) return true;

            for (int i = 0; i < Math.Max(a.Count, b.Count); i++)
            {
                int x = i < a.Count ? a[i] : 0, y = i < b.Count ? b[i] : 0;
                if (x != y) return x > y;
            }
            return !string.Equals(sa, sb, StringComparison.OrdinalIgnoreCase); // same numbers: only a different suffix counts
        }

        // "v2.9-b" -> [2, 9] and suffix "b". False when the numeric part isn't dot-separated integers.
        private static bool TryParse(string tag, out List<int> parts, out string suffix)
        {
            parts = new List<int>();
            suffix = "";
            if (string.IsNullOrWhiteSpace(tag)) return false;
            var s = tag.Trim().TrimStart('v', 'V');
            int dash = s.IndexOf('-');
            if (dash >= 0)
            {
                suffix = s.Substring(dash + 1);
                s = s.Substring(0, dash);
            }
            foreach (var piece in s.Split('.'))
            {
                if (!int.TryParse(piece, out var n) || n < 0) return false;
                parts.Add(n);
            }
            return parts.Count > 0;
        }
    }
}
