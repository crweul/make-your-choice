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
