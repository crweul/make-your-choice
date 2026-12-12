using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace MakeYourChoice
{
    /// <summary>
    /// Access to the Windows hosts file's Make Your Choice section.
    ///
    /// Constructed with a path (not a static) so the behavior can be unit-tested against a temp
    /// file instead of the live C:\Windows one. Reads parse the section; writes keep the original
    /// in-window semantics, including the "<path>.bak" overwrite timing — a backup is taken
    /// immediately before each write, so a second write replaces the first backup.
    /// </summary>
    public sealed class HostsFile
    {
        // Marker wrapping MYC's entries. Two occurrences delimit the section.
        public const string SectionMarker = "# --+ Make Your Choice +--";

        private readonly string _path;

        public HostsFile(string path)
        {
            _path = path ?? throw new ArgumentNullException(nameof(path));
        }

        private string BackupPath => _path + ".bak";

        /// <summary>
        /// Hostnames currently blocked by the section (the "0.0.0.0 host ..." lines), lowercased.
        /// The returned set is case-insensitive. Empty when the file or section is missing or
        /// unreadable.
        /// </summary>
        public HashSet<string> GetBlockedHostnames()
        {
            var blocked = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var text = ReadText();
            if (text == null) return blocked;

            var inner = GetSectionInner(Normalize(text));
            if (inner == null) return blocked;

            foreach (var rawLine in inner.Split('\n'))
            {
                var line = rawLine.Trim();
                if (string.IsNullOrEmpty(line) || line.StartsWith("#", StringComparison.Ordinal))
                    continue;

                var parts = line.Split((char[])null, StringSplitOptions.RemoveEmptyEntries);
                if (parts.Length < 2) continue;
                if (!string.Equals(parts[0], "0.0.0.0", StringComparison.Ordinal)) continue;

                for (int i = 1; i < parts.Length; i++)
                    blocked.Add(parts[i].ToLowerInvariant());
            }

            return blocked;
        }

        /// <summary>
        /// Lines outside the MYC section that map one of <paramref name="managedHostnames"/>, in
        /// their original trimmed form. These are entries from another tool (or an old run) that
        /// would fight the selection we are about to write. Empty when the file is unreadable.
        /// </summary>
        public List<string> FindConflicts(IEnumerable<string> managedHostnames)
        {
            var conflicts = new List<string>();
            var managed = new HashSet<string>(
                managedHostnames ?? Enumerable.Empty<string>(),
                StringComparer.OrdinalIgnoreCase);

            var text = ReadText();
            if (text == null) return conflicts;

            string normalized = Normalize(text);

            // Find the section markers.
            int firstMarker = normalized.IndexOf(SectionMarker, StringComparison.Ordinal);
            int secondMarker = firstMarker >= 0
                ? normalized.IndexOf(SectionMarker, firstMarker + SectionMarker.Length, StringComparison.Ordinal)
                : -1;

            // Content outside the markers is everything we do not own.
            string outsideContent;
            if (firstMarker >= 0 && secondMarker >= 0)
            {
                int afterSecond = secondMarker + SectionMarker.Length;
                outsideContent = normalized.Substring(0, firstMarker) +
                               (afterSecond < normalized.Length ? normalized.Substring(afterSecond) : "");
            }
            else if (firstMarker >= 0)
            {
                outsideContent = normalized.Substring(0, firstMarker);
            }
            else
            {
                outsideContent = normalized;
            }

            foreach (var line in outsideContent.Split('\n'))
            {
                var trimmed = line.Trim();

                if (string.IsNullOrWhiteSpace(trimmed) || trimmed.StartsWith("#"))
                    continue;

                var parts = trimmed.Split(new[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
                if (parts.Length >= 2)
                {
                    var hostname = parts[1].ToLowerInvariant();
                    if (managed.Contains(hostname) && !conflicts.Contains(trimmed))
                        conflicts.Add(trimmed);
                }
            }

            return conflicts;
        }

        /// <summary>
        /// True when the wrapped section contains GameLift endpoints, i.e. a selection is applied.
        /// Commented-out (allowed) entries still count: this answers "is our section present", not
        /// "is anything actually blocked" — use <see cref="GetBlockedHostnames"/> for that.
        /// </summary>
        public bool IsSectionActive()
        {
            var text = ReadText();
            if (text == null) return false;

            int first = text.IndexOf(SectionMarker, StringComparison.Ordinal);
            int last = first >= 0 ? text.IndexOf(SectionMarker, first + SectionMarker.Length, StringComparison.Ordinal) : -1;
            if (first < 0 || last < 0) return false;
            var inner = text.Substring(first + SectionMarker.Length, last - first - SectionMarker.Length);
            return inner.Contains("amazonaws") || inner.Contains("api.aws");
        }

        // ── writes ──────────────────────────────────────────────────

        /// <summary>
        /// Copies the current file to "&lt;path&gt;.bak", overwriting any previous backup. Throws when
        /// the source cannot be copied. Callers that tolerate a missing backup use the wrappers
        /// below, which match the old in-window behavior.
        /// </summary>
        public void Backup() => File.Copy(_path, BackupPath, true);

        /// <summary>
        /// Writes <paramref name="text"/> verbatim (no line-ending normalization) after a
        /// best-effort backup. Used to restore the Windows default template.
        /// </summary>
        public void WriteAllText(string text)
        {
            TryBackup();
            File.WriteAllText(_path, text);
        }

        /// <summary>
        /// Replaces (or appends) the wrapped MYC section, leaving everything outside the markers
        /// untouched, and writes CRLF regardless of the existing file's line endings. Backs up
        /// first; a failed backup does not block the write (same as the old in-window helper).
        /// </summary>
        public void WriteSection(string innerContent)
        {
            // Read current hosts (or empty if missing).
            string original = ReadText() ?? string.Empty;

            string lf = Normalize(original);
            int first = lf.IndexOf(SectionMarker, StringComparison.Ordinal);
            int last = first >= 0 ? lf.IndexOf(SectionMarker, first + SectionMarker.Length, StringComparison.Ordinal) : -1;

            // Build the new wrapped block (marker, content, marker) using LF first.
            string innerLf = Normalize(innerContent ?? string.Empty);
            if (innerLf.Length > 0 && !innerLf.EndsWith("\n")) innerLf += "\n";
            string wrapped = SectionMarker + "\n" + innerLf + SectionMarker + "\n";

            string newLf;
            if (first >= 0 && last >= 0)
            {
                // Replace everything from the first marker through the second marker.
                int afterLast = last + SectionMarker.Length;
                newLf = lf.Substring(0, first) + wrapped + lf.Substring(afterLast);
            }
            else if (first >= 0 && last < 0)
            {
                // Corrupt/partial state (one marker): replace from that marker to the end.
                newLf = lf.Substring(0, first) + wrapped;
            }
            else
            {
                // No markers present: append two blank lines, then our wrapped block.
                string suffix = (lf.EndsWith("\n") ? "\n" : "\n") + "\n" + wrapped;
                newLf = lf + suffix;
            }

            // Backup and write. A missing/unreadable file is a normal first-run case.
            TryBackup();
            File.WriteAllText(_path, newLf.Replace("\n", "\r\n"));
        }

        /// <summary>
        /// Deletes every line whose trimmed text matches one of <paramref name="lines"/>, preserving
        /// the order of the rest. Backs up first and lets read/backup/write errors propagate so the
        /// caller can report them (unlike WriteSection, whose backup is best-effort).
        /// </summary>
        public void RemoveLines(IEnumerable<string> lines)
        {
            string normalized = Normalize(File.ReadAllText(_path));
            var kept = normalized.Split('\n').ToList();
            var remove = new HashSet<string>(lines.Select(c => c.Trim()));

            for (int i = kept.Count - 1; i >= 0; i--)
            {
                if (remove.Contains(kept[i].Trim()))
                    kept.RemoveAt(i);
            }

            string cleaned = string.Join("\n", kept).Replace("\n", "\r\n");
            Backup();
            File.WriteAllText(_path, cleaned);
        }

        // Backup failures are ignored for section/default writes: the hosts file may not exist yet
        // (first apply), and failing to copy should not stop the write itself.
        private void TryBackup()
        {
            try { Backup(); } catch { /* ignore */ }
        }

        // Content between the two markers, or null when either marker is missing (a corrupt or
        // absent section is treated as "nothing here", never as a partial match).
        private static string GetSectionInner(string normalized)
        {
            var firstMarker = normalized.IndexOf(SectionMarker, StringComparison.Ordinal);
            if (firstMarker < 0) return null;
            var secondMarker = normalized.IndexOf(SectionMarker, firstMarker + SectionMarker.Length, StringComparison.Ordinal);
            if (secondMarker < 0) return null;

            return normalized.Substring(firstMarker + SectionMarker.Length,
                                       secondMarker - (firstMarker + SectionMarker.Length));
        }

        // Normalize line endings so marker lookup and line splitting behave the same for LF/CRLF.
        private static string Normalize(string text) => text.Replace("\r\n", "\n").Replace("\r", "\n");

        // A missing/unreadable hosts file is normal (nothing applied yet); callers treat null as
        // empty rather than surfacing an IO error.
        private string ReadText()
        {
            try { return File.ReadAllText(_path); }
            catch { return null; }
        }
    }
}
