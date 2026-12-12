using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// Queue-response parsing: DBQ's plain-text body and Kaery's JSON payload. These are the rules
    /// QUEUE_SPEC.md describes, pinned so a mirror/API change shows up as a failing test instead of
    /// a silently blank column.
    /// </summary>
    public class DbqClientTests
    {
        // ── ParseQueueText (DBQ plain text) ─────────────────────────

        [Fact]
        public void ParseQueueText_BothRoles_ReturnsDurations()
        {
            var result = DbqClient.ParseQueueText("Killer: 10m24s | Survivor: 12s");

            Assert.True(result.Ok);
            Assert.True(result.HasData);
            Assert.Equal("10m24s", result.KillerText);
            Assert.Equal("12s", result.SurvivorText);
            Assert.Equal("Killer: 10m24s | Survivor: 12s", result.RawText);
        }

        [Fact]
        public void ParseQueueText_IsCaseInsensitiveAndToleratesSpacing()
        {
            var result = DbqClient.ParseQueueText("killer:  5m  |  survivor:2m30s");

            Assert.True(result.Ok);
            Assert.Equal("5m", result.KillerText);
            Assert.Equal("2m30s", result.SurvivorText);
        }

        [Fact]
        public void ParseQueueText_SupportsHoursMinutesSeconds()
        {
            var result = DbqClient.ParseQueueText("Killer: 1h2m3s | Survivor: 59s");

            Assert.Equal("1h2m3s", result.KillerText);
            Assert.Equal("59s", result.SurvivorText);
        }

        [Fact]
        public void ParseQueueText_KillerOnly_LeavesSurvivorEmpty()
        {
            var result = DbqClient.ParseQueueText("Killer: 1h2m3s");

            Assert.True(result.Ok);
            Assert.Equal("1h2m3s", result.KillerText);
            Assert.Equal("", result.SurvivorText);
            Assert.Equal("Killer: 1h2m3s", result.RawText);
        }

        [Fact]
        public void ParseQueueText_SurvivorOnly_LeavesKillerEmpty()
        {
            var result = DbqClient.ParseQueueText("Survivor: 45s");

            Assert.True(result.Ok);
            Assert.Equal("", result.KillerText);
            Assert.Equal("45s", result.SurvivorText);
            Assert.Equal("Survivor: 45s", result.RawText);
        }

        [Fact]
        public void ParseQueueText_RoleWithoutDuration_IsIgnored()
        {
            var result = DbqClient.ParseQueueText("Killer: | Survivor: 12s");

            Assert.True(result.Ok);
            Assert.Equal("", result.KillerText);
            Assert.Equal("12s", result.SurvivorText);
            Assert.Equal("Survivor: 12s", result.RawText);
        }

        [Theory]
        [InlineData("HTTP 500")]
        [InlineData("HTTP 404 Not Found")]
        [InlineData("HTTP 200 OK")]
        public void ParseQueueText_HttpBodyIsFailureEvenWith200(string body)
        {
            var result = DbqClient.ParseQueueText(body);

            Assert.False(result.Ok);
            Assert.False(result.HasData);
            Assert.Equal("", result.RawText);
        }

        [Theory]
        [InlineData("Service Unavailable")]
        [InlineData("Killer Survivor")]
        [InlineData("")]
        [InlineData("   ")]
        public void ParseQueueText_NoRoleData_IsFailure(string body)
        {
            var result = DbqClient.ParseQueueText(body);

            Assert.False(result.Ok);
            Assert.False(result.HasData);
        }

        // ── ParseKaery (fallback JSON) ──────────────────────────────

        [Fact]
        public void ParseKaery_LiveEntry_IsParsedAndFormatted()
        {
            const string json = """
                {"estimations":[
                  {"region":"eu-west-1","mode":"live","tueurSecondes":140,"survivantSecondes":6}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.True(result.TryGetValue("eu-west-1", out var queue));
            Assert.True(queue.HasData);
            Assert.Equal("2m20s", queue.KillerText);
            Assert.Equal("6s", queue.SurvivorText);
            Assert.Equal("Killer: 2m20s | Survivor: 6s", queue.RawText);
        }

        [Fact]
        public void ParseKaery_LiveBeatsFallbackForSameRegion()
        {
            const string json = """
                {"estimations":[
                  {"region":"eu-west-1","mode":"ptb","tueurSecondes":100,"survivantSecondes":100},
                  {"region":"eu-west-1","mode":"live","tueurSecondes":200,"survivantSecondes":300}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.True(result.TryGetValue("eu-west-1", out var queue));
            Assert.Equal("3m20s", queue.KillerText);
            Assert.Equal("5m0s", queue.SurvivorText);
        }

        [Theory]
        [InlineData("ptb")]
        [InlineData("live-event")]
        public void ParseKaery_FallbackModeUsedWhenNoLiveEntryExists(string mode)
        {
            var json = $$"""
                {"estimations":[
                  {"region":"us-east-1","mode":"{{mode}}","tueurSecondes":100,"survivantSecondes":100}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.True(result.TryGetValue("us-east-1", out var queue));
            Assert.True(queue.HasData);
        }

        [Fact]
        public void ParseKaery_DisabledRegionIsSkippedEvenWithLiveValues()
        {
            const string json = """
                {"estimations":[
                  {"region":"ap-southeast-5","mode":"live","etatRegion":"desactivee",
                   "tueurSecondes":100,"survivantSecondes":100}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.Empty(result);
        }

        [Fact]
        public void ParseKaery_EntryWithoutModeIsIgnored()
        {
            const string json = """
                {"estimations":[
                  {"region":"us-east-1","tueurSecondes":100,"survivantSecondes":100}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.Empty(result);
        }

        [Fact]
        public void ParseKaery_LiveAndFallbackForDifferentRegionsBothAppear()
        {
            const string json = """
                {"estimations":[
                  {"region":"eu-west-1","mode":"live","tueurSecondes":6,"survivantSecondes":6},
                  {"region":"us-east-2","mode":"ptb","tueurSecondes":6,"survivantSecondes":6}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.Equal(2, result.Count);
        }

        [Theory]
        [InlineData(3723, "1h2m3s")]
        [InlineData(140, "2m20s")]
        [InlineData(60, "1m0s")]
        [InlineData(6, "6s")]
        [InlineData(0, "0s")]
        public void ParseKaery_FormatsSeconds(int seconds, string expected)
        {
            var json = $$"""
                {"estimations":[
                  {"region":"eu-west-1","mode":"live","tueurSecondes":{{seconds}}}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.True(result.TryGetValue("eu-west-1", out var queue));
            Assert.Equal(expected, queue.KillerText);
        }

        [Fact]
        public void ParseKaery_RoleMissingMeansEmptyText()
        {
            const string json = """
                {"estimations":[
                  {"region":"eu-west-1","mode":"live","survivantSecondes":45}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.True(result.TryGetValue("eu-west-1", out var queue));
            Assert.Equal("", queue.KillerText);
            Assert.Equal("45s", queue.SurvivorText);
        }

        [Fact]
        public void ParseKaery_NegativeSecondsAreIgnored()
        {
            const string json = """
                {"estimations":[
                  {"region":"eu-west-1","mode":"live","tueurSecondes":-5}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.Empty(result);
        }

        [Theory]
        [InlineData("")]
        [InlineData("not json")]
        [InlineData("{}")]
        [InlineData("""{"estimations":"nope"}""")]
        public void ParseKaery_InvalidOrEmptyPayload_ReturnsEmptyWithoutThrowing(string json)
        {
            var result = DbqClient.ParseKaery(json);

            Assert.Empty(result);
        }

        [Fact]
        public void ParseKaery_SkipsMalformedEntries()
        {
            const string json = """
                {"estimations":[
                  "not an object",
                  {"region":123,"mode":"live","tueurSecondes":6},
                  {"region":"","mode":"live","tueurSecondes":6},
                  {"region":"eu-west-1","mode":"live","tueurSecondes":6}
                ]}
                """;

            var result = DbqClient.ParseKaery(json);

            Assert.Single(result);
            Assert.True(result.ContainsKey("eu-west-1"));
        }
    }
}
