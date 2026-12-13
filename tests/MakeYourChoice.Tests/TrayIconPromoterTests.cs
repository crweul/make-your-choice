using System;
using MakeYourChoice;
using Xunit;

namespace MakeYourChoice.Tests
{
    public class TrayIconPromoterTests
    {
        [Fact]
        public void ShouldPromote_OnlyWhenValueIsAbsent()
        {
            Assert.True(TrayIconPromoter.ShouldPromote(null));
            Assert.False(TrayIconPromoter.ShouldPromote(0));
            Assert.False(TrayIconPromoter.ShouldPromote(1));
        }

        [Fact]
        public void PathsMatch_DirectPathsAreCaseInsensitive()
        {
            Assert.True(TrayIconPromoter.PathsMatch(
                @"C:\Users\Player\Tools\MakeYourChoice.exe",
                @"c:\users\player\tools\makeyourchoice.exe"));
            Assert.False(TrayIconPromoter.PathsMatch(
                @"C:\Users\Player\Tools\OtherApp.exe",
                @"C:\Users\Player\Tools\MakeYourChoice.exe"));
        }

        [Fact]
        public void PathsMatch_ExpandsKnownFolderGuidPrefix()
        {
            var programFilesId = Guid.Parse("6D809377-6AF0-444B-8957-A3773F02200E");
            string Resolver(Guid id) => id == programFilesId ? @"C:\Program Files" : null;

            Assert.True(TrayIconPromoter.PathsMatch(
                @"{6D809377-6AF0-444B-8957-A3773F02200E}\MakeYourChoice\MakeYourChoice.exe",
                @"C:\Program Files\MakeYourChoice\MakeYourChoice.exe",
                Resolver));

            Assert.False(TrayIconPromoter.PathsMatch(
                @"{6D809377-6AF0-444B-8957-A3773F02200E}\MakeYourChoice\MakeYourChoice.exe",
                @"C:\Users\Player\MakeYourChoice.exe",
                Resolver));
        }

        [Fact]
        public void PathsMatch_HandlesNullEmptyAndUnknownGuidGracefully()
        {
            Assert.False(TrayIconPromoter.PathsMatch(null, @"C:\MakeYourChoice.exe"));
            Assert.False(TrayIconPromoter.PathsMatch("", @"C:\MakeYourChoice.exe"));
            Assert.False(TrayIconPromoter.PathsMatch(@"{00000000-0000-0000-0000-000000000000}\app.exe", @"C:\app.exe", _ => null));
        }
    }
}
