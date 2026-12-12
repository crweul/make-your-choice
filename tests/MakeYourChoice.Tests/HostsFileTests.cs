using System;
using System.Collections.Generic;
using System.IO;
using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// Read-side hosts-file parsing: blocked-hostname extraction, conflict detection and the
    /// "is a selection applied" probe. Each test runs against a real temp file so the LF/CRLF
    /// normalization and the marker handling are exercised end to end.
    ///
    /// Write and backup behavior is still in MainWindow and is intentionally not covered here.
    /// </summary>
    public sealed class HostsFileTests : IDisposable
    {
        private readonly string _dir;
        private readonly string _path;

        public HostsFileTests()
        {
            _dir = Path.Combine(Path.GetTempPath(), "myc-hosts-tests-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(_dir);
            _path = Path.Combine(_dir, "hosts");
        }

        public void Dispose()
        {
            try { Directory.Delete(_dir, recursive: true); } catch { /* best effort */ }
        }

        // ── helpers ─────────────────────────────────────────────────

        // .bak location HostsFile uses for this temp file.
        private string BackupPath => _path + ".bak";

        private HostsFile WriteFile(string content, bool crlf = false)
        {
            if (crlf) content = content.Replace("\n", "\r\n");
            File.WriteAllText(_path, content);
            return new HostsFile(_path);
        }

        private static string Section(string inner) =>
            $"{HostsFile.SectionMarker}\n{inner}\n{HostsFile.SectionMarker}\n";

        // ── GetBlockedHostnames ─────────────────────────────────────

        [Fact]
        public void GetBlockedHostnames_ReturnsAllHostsOnMultiHostLines()
        {
            var hosts = WriteFile(Section(
                "0.0.0.0 a.example.com b.example.com\n" +
                "0.0.0.0 c.example.com"));

            var blocked = hosts.GetBlockedHostnames();

            Assert.Equal(3, blocked.Count);
            Assert.Contains("a.example.com", blocked);
            Assert.Contains("b.example.com", blocked);
            Assert.Contains("c.example.com", blocked);
        }

        [Fact]
        public void GetBlockedHostnames_StoresHostnamesLowercased()
        {
            var hosts = WriteFile(Section("0.0.0.0 GAMELIFT.EU-WEST-2.AMAZONAWS.COM"));

            var blocked = hosts.GetBlockedHostnames();

            Assert.All(blocked, h => Assert.Equal(h.ToLowerInvariant(), h));
            Assert.Contains("gamelift.eu-west-2.amazonaws.com", blocked);
        }

        [Fact]
        public void GetBlockedHostnames_IgnoresCommentsAndBlankLines()
        {
            var hosts = WriteFile(Section(
                "# 0.0.0.0 commented.example.com\n" +
                "\n" +
                "0.0.0.0 real.example.com"));

            var blocked = hosts.GetBlockedHostnames();

            Assert.Single(blocked);
            Assert.Contains("real.example.com", blocked);
        }

        [Theory]
        [InlineData("127.0.0.1")]
        [InlineData("::1")]
        [InlineData("192.168.1.10")]
        public void GetBlockedHostnames_IgnoresNonBlockingAddresses(string address)
        {
            var hosts = WriteFile(Section($"{address} local.example.com\n0.0.0.0 blocked.example.com"));

            var blocked = hosts.GetBlockedHostnames();

            Assert.Single(blocked);
            Assert.Contains("blocked.example.com", blocked);
        }

        [Fact]
        public void GetBlockedHostnames_IgnoresHostsOutsideTheSection()
        {
            var hosts = WriteFile(
                "0.0.0.0 outside.example.com\n" +
                Section("0.0.0.0 inside.example.com") +
                "0.0.0.0 after.example.com\n");

            var blocked = hosts.GetBlockedHostnames();

            Assert.Single(blocked);
            Assert.Contains("inside.example.com", blocked);
        }

        [Fact]
        public void GetBlockedHostnames_NoSection_ReturnsEmpty()
        {
            var hosts = WriteFile("127.0.0.1 localhost\n0.0.0.0 unmanaged.example.com\n");

            Assert.Empty(hosts.GetBlockedHostnames());
        }

        [Fact]
        public void GetBlockedHostnames_SingleMarker_ReturnsEmpty()
        {
            // A lone marker is a corrupt/partial state; it is treated as "no section" rather than
            // parsing everything after it.
            var hosts = WriteFile($"{HostsFile.SectionMarker}\n0.0.0.0 a.example.com\n");

            Assert.Empty(hosts.GetBlockedHostnames());
        }

        [Fact]
        public void GetBlockedHostnames_MissingFile_ReturnsEmptyWithoutThrowing()
        {
            var hosts = new HostsFile(Path.Combine(_dir, "does-not-exist"));

            Assert.Empty(hosts.GetBlockedHostnames());
        }

        [Theory]
        [InlineData(false)]
        [InlineData(true)]
        public void GetBlockedHostnames_HandlesLfAndCrlf(bool crlf)
        {
            var hosts = WriteFile(Section("0.0.0.0 a.example.com b.example.com"), crlf);

            var blocked = hosts.GetBlockedHostnames();

            Assert.Equal(2, blocked.Count);
        }

        [Fact]
        public void GetBlockedHostnames_HandlesTabsAndExtraWhitespace()
        {
            var hosts = WriteFile(Section("0.0.0.0\ta.example.com\t\t b.example.com"));

            var blocked = hosts.GetBlockedHostnames();

            Assert.Equal(2, blocked.Count);
        }

        // ── FindConflicts ───────────────────────────────────────────

        [Fact]
        public void FindConflicts_ReportsManagedHostOutsideSectionOnly()
        {
            var hosts = WriteFile(
                "0.0.0.0 outside.example.com\n" +
                Section("0.0.0.0 inside.example.com"));

            var conflicts = hosts.FindConflicts(new[] { "outside.example.com", "inside.example.com" });

            Assert.Single(conflicts);
            Assert.Equal("0.0.0.0 outside.example.com", conflicts[0]);
        }

        [Fact]
        public void FindConflicts_IgnoresUnmanagedHosts()
        {
            var hosts = WriteFile("0.0.0.0 other.example.com\n");

            Assert.Empty(hosts.FindConflicts(new[] { "managed.example.com" }));
        }

        [Fact]
        public void FindConflicts_DeduplicatesIdenticalLines()
        {
            var hosts = WriteFile(
                "0.0.0.0 managed.example.com\n" +
                "0.0.0.0 managed.example.com\n");

            Assert.Single(hosts.FindConflicts(new[] { "managed.example.com" }));
        }

        [Fact]
        public void FindConflicts_IgnoresCommentedLines()
        {
            var hosts = WriteFile("# 0.0.0.0 managed.example.com\n");

            Assert.Empty(hosts.FindConflicts(new[] { "managed.example.com" }));
        }

        [Fact]
        public void FindConflicts_MatchesHostnameCaseInsensitively()
        {
            var hosts = WriteFile("0.0.0.0 GAMELIFT.EU-WEST-2.AMAZONAWS.COM\n");

            var conflicts = hosts.FindConflicts(new[] { "gamelift.eu-west-2.amazonaws.com" });

            Assert.Single(conflicts);
            Assert.Equal("0.0.0.0 GAMELIFT.EU-WEST-2.AMAZONAWS.COM", conflicts[0]);
        }

        [Fact]
        public void FindConflicts_HandlesTabSeparatedLines()
        {
            var hosts = WriteFile("0.0.0.0\tmanaged.example.com\n");

            Assert.Single(hosts.FindConflicts(new[] { "managed.example.com" }));
        }

        [Fact]
        public void FindConflicts_PreservesTheOriginalLineText()
        {
            var hosts = WriteFile("0.0.0.0   managed.example.com   # note\n");

            var conflicts = hosts.FindConflicts(new[] { "managed.example.com" });

            Assert.Single(conflicts);
            Assert.Equal("0.0.0.0   managed.example.com   # note", conflicts[0]);
        }

        [Fact]
        public void FindConflicts_MissingFile_ReturnsEmptyWithoutThrowing()
        {
            var hosts = new HostsFile(Path.Combine(_dir, "does-not-exist"));

            Assert.Empty(hosts.FindConflicts(new[] { "managed.example.com" }));
        }

        [Fact]
        public void FindConflicts_NullManagedList_ReturnsEmpty()
        {
            var hosts = WriteFile("0.0.0.0 managed.example.com\n");

            Assert.Empty(hosts.FindConflicts(null));
        }

        [Fact]
        public void FindConflicts_SingleMarker_DoesNotTreatTrailingContentAsOutside()
        {
            // Matches the previous in-window behavior: with only the first marker present the
            // content after it is dropped rather than scanned, so a lone, corrupt marker cannot
            // produce phantom conflicts.
            var hosts = WriteFile($"{HostsFile.SectionMarker}\n0.0.0.0 managed.example.com\n");

            Assert.Empty(hosts.FindConflicts(new[] { "managed.example.com" }));
        }

        [Fact]
        public void FindConflicts_HandlesCrlfFiles()
        {
            var hosts = WriteFile(
                "0.0.0.0 outside.example.com\n" +
                Section("0.0.0.0 inside.example.com"),
                crlf: true);

            var conflicts = hosts.FindConflicts(new[] { "outside.example.com", "inside.example.com" });

            Assert.Single(conflicts);
            Assert.Equal("0.0.0.0 outside.example.com", conflicts[0]);
        }

        // ── IsSectionActive ─────────────────────────────────────────

        [Fact]
        public void IsSectionActive_TrueForGameLiftServiceEndpoint()
        {
            var hosts = WriteFile(Section("0.0.0.0 gamelift.eu-west-2.amazonaws.com"));

            Assert.True(hosts.IsSectionActive());
        }

        [Fact]
        public void IsSectionActive_TrueForPingEndpointOnApiAws()
        {
            var hosts = WriteFile(Section("0.0.0.0 gamelift-ping.eu-west-2.api.aws"));

            Assert.True(hosts.IsSectionActive());
        }

        [Theory]
        [InlineData("")]
        [InlineData("0.0.0.0 unrelated.example.com")]
        [InlineData("# a comment only")]
        public void IsSectionActive_FalseForEmptyOrUnrelatedSection(string inner)
        {
            var hosts = WriteFile(Section(inner));

            Assert.False(hosts.IsSectionActive());
        }

        [Fact]
        public void IsSectionActive_FalseWithoutMarkers()
        {
            var hosts = WriteFile("0.0.0.0 gamelift.eu-west-2.amazonaws.com\n");

            Assert.False(hosts.IsSectionActive());
        }

        [Fact]
        public void IsSectionActive_FalseWhenFileMissing()
        {
            var hosts = new HostsFile(Path.Combine(_dir, "does-not-exist"));

            Assert.False(hosts.IsSectionActive());
        }

        [Fact]
        public void IsSectionActive_IgnoresContentOutsideSection()
        {
            var hosts = WriteFile(
                "0.0.0.0 gamelift.eu-west-2.amazonaws.com\n" +
                Section(""));

            Assert.False(hosts.IsSectionActive());
        }

        [Fact]
        public void IsSectionActive_CommentedOutSelectionStillCounts()
        {
            // Documented quirk: an allowed region is written commented out, so a section holding
            // only "# host" lines still counts as active. GetBlockedHostnames is the method that
            // distinguishes "section present" from "something actually blocked".
            var hosts = WriteFile(Section("# gamelift.eu-west-2.amazonaws.com"));

            Assert.True(hosts.IsSectionActive());
            Assert.Empty(hosts.GetBlockedHostnames());
        }

        // ── WriteSection ────────────────────────────────────────────

        [Fact]
        public void WriteSection_AppendsWrappedBlockToExistingContent()
        {
            var hosts = WriteFile("127.0.0.1 localhost\n");

            hosts.WriteSection("0.0.0.0 a.example.com\n");

            var text = File.ReadAllText(_path);
            Assert.Contains("127.0.0.1 localhost", text);
            Assert.Equal(2, CountOccurrences(text, HostsFile.SectionMarker));
            Assert.Contains("0.0.0.0 a.example.com", text);
        }

        [Fact]
        public void WriteSection_EmptyFileKeepsTheTwoLeadingNewlines()
        {
            // Known quirk, preserved: appending always prefixes two newlines, so a brand-new file
            // starts with two blank lines before the marker. Pinned so a later cleanup is a
            // deliberate change rather than an accidental one.
            var hosts = new HostsFile(_path);

            hosts.WriteSection("0.0.0.0 a.example.com\n");

            var text = File.ReadAllText(_path);
            Assert.StartsWith("\r\n\r\n" + HostsFile.SectionMarker, text);
        }

        [Fact]
        public void WriteSection_ReplacesExistingSectionAndKeepsOutsideLines()
        {
            var hosts = WriteFile(
                "127.0.0.1 localhost\n" +
                Section("0.0.0.0 old.example.com") +
                "10.0.0.1 after.example.com\n");

            hosts.WriteSection("0.0.0.0 new.example.com\n");

            var text = File.ReadAllText(_path);
            Assert.Contains("127.0.0.1 localhost", text);
            Assert.Contains("10.0.0.1 after.example.com", text);
            Assert.Contains("new.example.com", text);
            Assert.DoesNotContain("old.example.com", text);
            Assert.Equal(2, CountOccurrences(text, HostsFile.SectionMarker));
        }

        [Fact]
        public void WriteSection_AddsOneNewlinePerRewriteAfterTheClosingMarker()
        {
            // Known quirk, preserved: the existing text after the closing marker is kept verbatim,
            // and the wrapped block already ends with a newline, so every rewrite grows the file by
            // one blank line. Pinned rather than fixed so the change is deliberate.
            var hosts = WriteFile("127.0.0.1 localhost\n");
            hosts.WriteSection("0.0.0.0 a.example.com\n");
            var afterFirst = File.ReadAllText(_path);

            hosts.WriteSection("0.0.0.0 a.example.com\n");

            Assert.Equal(afterFirst + "\r\n", File.ReadAllText(_path));
        }

        [Fact]
        public void WriteSection_SingleMarkerReplacesFromMarkerToEnd()
        {
            var hosts = WriteFile(
                "127.0.0.1 localhost\n" +
                HostsFile.SectionMarker + "\n" +
                "leftover.example.com\n");

            hosts.WriteSection("0.0.0.0 a.example.com\n");

            var text = File.ReadAllText(_path);
            Assert.Contains("127.0.0.1 localhost", text);
            Assert.DoesNotContain("leftover.example.com", text);
            Assert.Equal(2, CountOccurrences(text, HostsFile.SectionMarker));
        }

        [Fact]
        public void WriteSection_AddsTrailingNewlineToInnerContent()
        {
            var hosts = WriteFile("");

            hosts.WriteSection("0.0.0.0 a.example.com"); // no trailing newline

            var text = File.ReadAllText(_path);
            Assert.Contains("0.0.0.0 a.example.com\r\n" + HostsFile.SectionMarker, text);
        }

        [Fact]
        public void WriteSection_HonorsEmptyInnerContent()
        {
            var hosts = WriteFile(Section("0.0.0.0 a.example.com"));

            hosts.WriteSection(string.Empty);

            var text = File.ReadAllText(_path);
            Assert.Equal(2, CountOccurrences(text, HostsFile.SectionMarker));
            Assert.Empty(new HostsFile(_path).GetBlockedHostnames());
        }

        [Theory]
        [InlineData(false)]
        [InlineData(true)]
        public void WriteSection_WritesCrlfAndNormalizesInnerContent(bool crlfSource)
        {
            var hosts = WriteFile("127.0.0.1 localhost\n", crlfSource);

            hosts.WriteSection("0.0.0.0 a.example.com\n0.0.0.0 b.example.com\n");

            var text = File.ReadAllText(_path);
            Assert.Contains("\r\n", text);
            Assert.DoesNotContain("\n\n", text); // no bare LF left behind
            Assert.DoesNotContain("a.example.com\n0.0.0.0 b", text);
        }

        [Fact]
        public void WriteSection_BacksUpThePreWriteContent()
        {
            var original = "127.0.0.1 localhost\n";
            var hosts = WriteFile(original);

            hosts.WriteSection("0.0.0.0 a.example.com\n");

            Assert.Equal(original, File.ReadAllText(BackupPath));
        }

        [Fact]
        public void WriteSection_SecondWriteOverwritesTheFirstBackup()
        {
            // .bak overwrite timing is intentional: each write backs up the file as it was just
            // before that write, so only the most recent pre-write state survives in .bak.
            var hosts = WriteFile("prewrite-token\n");
            hosts.WriteSection("first-token\n");
            var afterFirst = File.ReadAllText(_path);

            hosts.WriteSection("second-token\n");

            Assert.Equal(afterFirst, File.ReadAllText(BackupPath));
            Assert.DoesNotContain("second-token", File.ReadAllText(BackupPath));
        }

        [Fact]
        public void WriteSection_MissingFileIsTreatedAsEmptyAndDoesNotThrow()
        {
            var hosts = new HostsFile(_path);

            hosts.WriteSection("0.0.0.0 a.example.com\n");

            Assert.True(File.Exists(_path));
            Assert.False(File.Exists(BackupPath)); // nothing to back up
            Assert.Contains("0.0.0.0 a.example.com", File.ReadAllText(_path));
        }

        // ── WriteAllText ────────────────────────────────────────────

        [Fact]
        public void WriteAllText_ReplacesTheWholeFileVerbatim()
        {
            var hosts = WriteFile("old content\n");
            const string replacement = "# default hosts\r\n127.0.0.1 localhost\r\n";

            hosts.WriteAllText(replacement);

            Assert.Equal(replacement, File.ReadAllText(_path));
        }

        [Fact]
        public void WriteAllText_BacksUpThePreviousContent()
        {
            var hosts = WriteFile("old content\n");

            hosts.WriteAllText("new content");

            Assert.Equal("old content\n", File.ReadAllText(BackupPath));
        }

        [Fact]
        public void WriteAllText_MissingFileStillWritesWithoutABackup()
        {
            var hosts = new HostsFile(_path);

            hosts.WriteAllText("new content");

            Assert.Equal("new content", File.ReadAllText(_path));
            Assert.False(File.Exists(BackupPath));
        }

        // ── RemoveLines ─────────────────────────────────────────────

        [Fact]
        public void RemoveLines_DeletesMatchingLinesAndKeepsOrder()
        {
            var hosts = WriteFile("first\nsecond\nthird\n");

            hosts.RemoveLines(new[] { "second" });

            Assert.Equal("first\r\nthird\r\n", File.ReadAllText(_path));
        }

        [Fact]
        public void RemoveLines_MatchesAfterTrimmingBothSides()
        {
            var hosts = WriteFile("  0.0.0.0 a.example.com  \nkeep\n");

            hosts.RemoveLines(new[] { " 0.0.0.0 a.example.com " });

            Assert.Equal("keep\r\n", File.ReadAllText(_path));
        }

        [Fact]
        public void RemoveLines_LeavesUnmatchedLinesAlone()
        {
            var original = "0.0.0.0 other.example.com\n# comment\n";
            var hosts = WriteFile(original);

            hosts.RemoveLines(new[] { "0.0.0.0 managed.example.com" });

            Assert.Equal(original.Replace("\n", "\r\n"), File.ReadAllText(_path));
        }

        [Fact]
        public void RemoveLines_BacksUpThePreWriteContent()
        {
            var original = "first\nsecond\nthird\n";
            var hosts = WriteFile(original);

            hosts.RemoveLines(new[] { "second" });

            Assert.Equal(original, File.ReadAllText(BackupPath));
        }

        [Fact]
        public void RemoveLines_HandlesCrlfInput()
        {
            var hosts = WriteFile("first\nsecond\nthird\n", crlf: true);

            hosts.RemoveLines(new[] { "second" });

            Assert.Equal("first\r\nthird\r\n", File.ReadAllText(_path));
        }

        [Fact]
        public void RemoveLines_MissingFileThrows()
        {
            // Unlike the section writes, this path has no best-effort wrapper: callers catch and
            // show an error, which is the previous in-window behavior.
            var hosts = new HostsFile(_path);

            Assert.ThrowsAny<IOException>(() => hosts.RemoveLines(new[] { "x" }));
        }

        // ── Backup ──────────────────────────────────────────────────

        [Fact]
        public void Backup_CopiesCurrentContentToBak()
        {
            var hosts = WriteFile("current\n");

            hosts.Backup();

            Assert.Equal("current\n", File.ReadAllText(BackupPath));
        }

        [Fact]
        public void Backup_OverwritesAnExistingBak()
        {
            var hosts = WriteFile("current\n");
            File.WriteAllText(BackupPath, "stale\n");

            hosts.Backup();

            Assert.Equal("current\n", File.ReadAllText(BackupPath));
        }

        [Fact]
        public void Backup_MissingFileThrows()
        {
            var hosts = new HostsFile(_path);

            Assert.ThrowsAny<IOException>(() => hosts.Backup());
        }

        private static int CountOccurrences(string text, string needle)
        {
            int count = 0, index = 0;
            while ((index = text.IndexOf(needle, index, StringComparison.Ordinal)) >= 0)
            {
                count++;
                index += needle.Length;
            }
            return count;
        }
    }
}
