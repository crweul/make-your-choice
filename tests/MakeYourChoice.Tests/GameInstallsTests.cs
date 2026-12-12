using System;
using System.IO;
using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// The game folder setting is optional: Steam and Epic installs are found from their own records.
    /// These cover the parsers for those records.
    /// </summary>
    public sealed class GameInstallsTests
    {
        [Fact]
        public void ParseSteamLibraryPaths_ReadsEveryLibraryAndUnescapes()
        {
            const string vdf = @"""libraryfolders""
{
	""0""
	{
		""path""		""C:\\Program Files (x86)\\Steam""
		""label""		""""
		""apps""
		{
			""228980""		""0""
		}
	}
	""1""
	{
		""path""		""D:\\SteamLibrary""
		""apps""
		{
			""381210""		""51539607552""
		}
	}
}";
            var paths = GameInstalls.ParseSteamLibraryPaths(vdf);
            Assert.Equal(new[] { @"C:\Program Files (x86)\Steam", @"D:\SteamLibrary" }, paths);
        }

        [Fact]
        public void ParseSteamLibraryPaths_EmptyInput()
        {
            Assert.Empty(GameInstalls.ParseSteamLibraryPaths(""));
            Assert.Empty(GameInstalls.ParseSteamLibraryPaths(null));
        }

        [Theory]
        [InlineData("Dead by Daylight", "Win64", "DeadByDaylight-Win64-Shipping.exe")] // Steam
        [InlineData("DeadByDaylight", "Win64", "DeadByDaylight-EGS-Shipping.exe")]     // Epic
        public void IsUsableGamePath_AcceptsSteamAndEpicFolders(string rootName, string platform, string exe)
        {
            var temp = Path.Combine(Path.GetTempPath(), "myc-test-" + Guid.NewGuid().ToString("N"));
            try
            {
                var root = Path.Combine(temp, rootName);
                var bin = Path.Combine(root, "DeadByDaylight", "Binaries", platform);
                Directory.CreateDirectory(bin);
                File.WriteAllText(Path.Combine(bin, exe), "");

                Assert.True(GameInstalls.IsUsableGamePath(root));
                Assert.True(GameInstalls.IsUsableGamePath(Path.Combine(bin, exe)));
                Assert.False(GameInstalls.IsUsableGamePath(Path.Combine(temp, "missing")));
                Assert.False(GameInstalls.IsUsableGamePath(""));
            }
            finally
            {
                try { Directory.Delete(temp, true); } catch { }
            }
        }

        [Fact]
        public void IsUsableGamePath_AcceptsInstallRootBeforeBinariesExist()
        {
            var temp = Path.Combine(Path.GetTempPath(), "myc-test-" + Guid.NewGuid().ToString("N"));
            try
            {
                Directory.CreateDirectory(Path.Combine(temp, "EasyAntiCheat"));
                Assert.True(GameInstalls.IsUsableGamePath(temp));
            }
            finally
            {
                try { Directory.Delete(temp, true); } catch { }
            }
        }

        [Fact]
        public void ParseEpicManifest_DeadByDaylight()
        {
            const string json = @"{ ""DisplayName"": ""Dead by Daylight"", ""InstallLocation"": ""E:\\Epic Games\\DeadByDaylight"" }";
            Assert.Equal(@"E:\Epic Games\DeadByDaylight", GameInstalls.ParseEpicManifestInstallLocation(json));
        }

        [Theory]
        [InlineData(@"{ ""DisplayName"": ""Fortnite"", ""InstallLocation"": ""E:\\Epic Games\\Fortnite"" }")]
        [InlineData(@"{ ""InstallLocation"": ""E:\\x"" }")]
        [InlineData("not json")]
        public void ParseEpicManifest_OtherGamesAndJunkAreIgnored(string json)
        {
            Assert.Null(GameInstalls.ParseEpicManifestInstallLocation(json));
        }
    }
}
