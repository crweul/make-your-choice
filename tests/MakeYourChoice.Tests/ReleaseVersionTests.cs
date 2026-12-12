using Xunit;

namespace MakeYourChoice.Tests
{
    public sealed class ReleaseVersionTests
    {
        [Theory]
        [InlineData("v3.0", "v2.9-b", true)]
        [InlineData("v3.1", "v3.0", true)]
        [InlineData("v3.0.1", "v3.0", true)]
        [InlineData("v10.0", "v9.9", true)]
        [InlineData("v2.9-b", "v3.0", false)]  // running a newer build than the latest release
        [InlineData("v3.0", "v3.0", false)]
        [InlineData("V3.0", "v3.0", false)]
        [InlineData("v3.0", "v3.0.0", false)]
        [InlineData("v2.9-b", "v2.9", true)]   // same numbers, different suffix: still offered
        [InlineData("nightly", "v3.0", true)]  // unparseable: any difference counts, as before
        [InlineData("", "v3.0", false)]
        [InlineData(null, "v3.0", false)]
        public void IsNewer(string latest, string current, bool expected)
        {
            Assert.Equal(expected, ReleaseVersion.IsNewer(latest, current));
        }
    }
}
