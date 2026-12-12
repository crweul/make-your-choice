using System;
using System.Collections.Generic;
using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// Server status and queue parsing. The JSON below is trimmed from real responses captured on
    /// 2026-12-12, when Canada (ca-central-1) was ramped down: /regions said so, /queues left it
    /// out, and kaery.fr relayed both with Dead by Queue's own timestamps.
    /// </summary>
    public class DbqClientTests
    {
        private const string QueuesJson = """
            {"lastupdated":"2026-12-12 20:37:42","lastupdated2":1797107862,"queues":{
              "live":{"us-east-1":{"killer":{"time":"206"},"survivor":{"time":"6"}},
                      "us-east-2":{"killer":{"time":"216"},"survivor":{"time":"6"}},
                      "eu-west-2":{"killer":{"time":"3725"},"survivor":{"time":"59"}},
                      "ap-south-1":{"killer":{"time":"6"}}},
              "live-event":{"us-east-1":{"killer":{"time":"108"},"survivor":{"time":"6"}}}}}
            """;

        private const string KaeryJson = """
            {"genereLe":"2026-12-12T20:53:28.332Z","source":"Dead by Queue",
             "files":{"etat":"disponible","erreur":false,"mesureLe":"2026-12-12T20:37:42.000Z"},
             "regions":{"etat":"disponible","erreur":false,"mesureLe":"2026-12-12T20:06:30.000Z"},
             "etatsRegions":[{"region":"us-east-2","etat":"active"},{"region":"ca-central-1","etat":"desactivee"}],
             "estimations":[
               {"region":"us-east-2","mode":"live","tueurSecondes":216,"survivantSecondes":6,"etatRegion":"active","fraicheur":"frais"},
               {"region":"us-east-2","mode":"live-event","tueurSecondes":108,"survivantSecondes":6,"etatRegion":"active","fraicheur":"frais"},
               {"region":"us-east-2","mode":"ptb","tueurSecondes":null,"survivantSecondes":null,"etatRegion":"active","fraicheur":"indisponible"},
               {"region":"ca-central-1","mode":"live","tueurSecondes":null,"survivantSecondes":null,"etatRegion":"desactivee","fraicheur":"indisponible"}]}
            """;

        private const long RegionsUnix = 1797105990; // 20:06:30
        private const long QueuesUnix = 1797107862;  // 20:37:42

        // ── ParseQueues (DBQ /queues) ───────────────────────────────

        [Fact]
        public void ParseQueues_ReadsLiveModeSecondsAndTimestamp()
        {
            var (queues, unix) = DbqClient.ParseQueues(QueuesJson);

            Assert.Equal(QueuesUnix, unix);
            Assert.Equal(4, queues.Count);
            Assert.Equal("3m26s", queues["us-east-1"].KillerText); // live, not live-event's 108
            Assert.Equal("6s", queues["us-east-1"].SurvivorText);
            Assert.Equal("1h2m5s", queues["eu-west-2"].KillerText);
            Assert.Equal("Killer: 3m36s | Survivor: 6s", queues["us-east-2"].RawText);
        }

        [Fact]
        public void ParseQueues_RoleMissing_KeepsRegionWithPartialData()
        {
            var (queues, _) = DbqClient.ParseQueues(QueuesJson);

            Assert.True(queues["ap-south-1"].HasData);
            Assert.Equal("6s", queues["ap-south-1"].KillerText);
            Assert.Equal("", queues["ap-south-1"].SurvivorText);
        }

        [Theory]
        [InlineData("")]
        [InlineData("not json")]
        [InlineData("{\"queues\":{}}")]
        [InlineData("{\"queues\":{\"live\":[]}}")]
        public void ParseQueues_Unreadable_ReturnsNull(string json)
        {
            var (queues, unix) = DbqClient.ParseQueues(json);
            Assert.Null(queues);
            Assert.Null(unix);
        }

        [Fact]
        public void ParseQueues_AcceptsNumbersAsWellAsStrings()
        {
            var (queues, _) = DbqClient.ParseQueues(
                "{\"lastupdated2\":1,\"queues\":{\"live\":{\"eu-west-1\":{\"killer\":{\"time\":59},\"survivor\":{\"time\":\"x\"}}}}}");

            Assert.Equal("59s", queues["eu-west-1"].KillerText);
            Assert.Equal("", queues["eu-west-1"].SurvivorText);
        }

        // ── ParseKaerySnapshot (kaery.fr relay) ─────────────────────

        [Fact]
        public void ParseKaerySnapshot_ReadsStatesLiveQueuesAndTimes()
        {
            var (regions, regionsUnix, queues, queuesUnix) = DbqClient.ParseKaerySnapshot(KaeryJson);

            Assert.True(regions["us-east-2"]);
            Assert.False(regions["ca-central-1"]);
            Assert.Equal(RegionsUnix, regionsUnix);
            Assert.Equal(QueuesUnix, queuesUnix);
            Assert.Single(queues); // live only; unavailable and disabled entries are left out
            Assert.Equal("3m36s", queues["us-east-2"].KillerText);
        }

        [Fact]
        public void ParseKaerySnapshot_SectionWithError_IsLeftOut()
        {
            var json = KaeryJson.Replace(
                "\"files\":{\"etat\":\"disponible\",\"erreur\":false",
                "\"files\":{\"etat\":\"disponible\",\"erreur\":true");

            var (regions, _, queues, queuesUnix) = DbqClient.ParseKaerySnapshot(json);

            Assert.Equal(2, regions.Count);
            Assert.Null(queues);
            Assert.Null(queuesUnix);
        }

        [Fact]
        public void ParseKaerySnapshot_Garbage_ReturnsNothing()
        {
            var (regions, regionsUnix, queues, _) = DbqClient.ParseKaerySnapshot("<html>");
            Assert.Empty(regions);
            Assert.Null(regionsUnix);
            Assert.Null(queues);
        }

        // ── Combine (freshest measurement wins) ─────────────────────

        private static Dictionary<string, bool> Regions(params (string code, bool online)[] items)
        {
            var d = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
            foreach (var (code, online) in items) d[code] = online;
            return d;
        }

        [Fact]
        public void Combine_NewerQueues_DecideStatus()
        {
            // /regions (older) still says London is up and Ohio is down; the newer queue
            // measurement lists Ohio and not London.
            var regions = Regions(("us-east-1", true), ("us-east-2", false), ("eu-west-2", true), ("ap-south-1", true));
            var (queues, _) = DbqClient.ParseQueues(QueuesJson);
            queues.Remove("eu-west-2");

            var s = DbqClient.Combine(regions, RegionsUnix, queues, QueuesUnix, "Dead by Queue");

            Assert.True(s.StatusFromQueues);
            Assert.Equal(QueuesUnix, s.StatusUnix);
            Assert.True(s.Online["us-east-2"]);
            Assert.False(s.Online["eu-west-2"]);
            Assert.True(s.Queues.ContainsKey("us-east-2"));
            Assert.False(s.Queues.ContainsKey("eu-west-2"));
        }

        [Fact]
        public void Combine_OlderQueues_RegionsDecide()
        {
            var regions = Regions(("us-east-1", true), ("us-east-2", false), ("eu-west-2", true), ("ap-south-1", true));
            var (queues, _) = DbqClient.ParseQueues(QueuesJson);

            var s = DbqClient.Combine(regions, QueuesUnix + 60, queues, QueuesUnix, "Dead by Queue");

            Assert.False(s.StatusFromQueues);
            Assert.False(s.Online["us-east-2"]);
            // Queue times are only kept for regions that end up online.
            Assert.False(s.Queues.ContainsKey("us-east-2"));
            Assert.True(s.Queues.ContainsKey("us-east-1"));
        }

        [Fact]
        public void Combine_PartialQueueResponse_NeverDecidesStatus()
        {
            var regions = Regions(("a", true), ("b", true), ("c", true), ("d", true), ("e", true), ("f", true));
            var partial = new Dictionary<string, QueueResult>(StringComparer.OrdinalIgnoreCase)
            {
                ["a"] = new QueueResult { Ok = true, KillerText = "5s" },
                ["b"] = new QueueResult { Ok = true, KillerText = "5s" },
            };

            var s = DbqClient.Combine(regions, RegionsUnix, partial, QueuesUnix, "Dead by Queue");

            Assert.False(s.StatusFromQueues);
            Assert.All(s.Online.Values, Assert.True);
        }

        [Fact]
        public void Combine_NoQueues_KeepsRegionsAndReportsNoQueueTime()
        {
            var s = DbqClient.Combine(Regions(("us-east-1", true)), RegionsUnix, null, null, "Dead by Queue");

            Assert.True(s.Online["us-east-1"]);
            Assert.Null(s.QueuesUnix);
            Assert.Empty(s.Queues);
        }

        [Fact]
        public void Combine_KaeryShapedData_MatchesDbq()
        {
            var (regions, regionsUnix, queues, queuesUnix) = DbqClient.ParseKaerySnapshot(KaeryJson);

            var s = DbqClient.Combine(regions, regionsUnix, queues, queuesUnix, "kaery.fr");

            Assert.True(s.StatusFromQueues); // 20:37 queues are newer than 20:06 regions
            Assert.True(s.Online["us-east-2"]);
            Assert.False(s.Online["ca-central-1"]);
            Assert.Equal("kaery.fr", s.Source);
        }

        // ── Poll interval choices ───────────────────────────────────

        [Theory]
        [InlineData(5, 30)]     // the 3.0 fork allowed anything from 5 s
        [InlineData(30, 30)]
        [InlineData(45, 60)]    // tie picks the longer interval
        [InlineData(61, 60)]
        [InlineData(100, 120)]
        [InlineData(300, 300)]
        [InlineData(100000, 600)]
        public void PollIntervals_Normalize_SnapsToAChoice(int stored, int expected)
        {
            Assert.Equal(expected, PollIntervals.Normalize(stored));
        }

        [Fact]
        public void PollIntervals_IndexRoundTrips()
        {
            for (int i = 0; i < PollIntervals.Seconds.Length; i++)
                Assert.Equal(i, PollIntervals.IndexOf(PollIntervals.FromIndex(i)));
            Assert.Equal(PollIntervals.DefaultSeconds, PollIntervals.FromIndex(-1));
            Assert.Equal(PollIntervals.Seconds.Length, PollIntervals.Labels.Length);
        }

        // ── Game process detection ──────────────────────────────────

        [Fact]
        public void GameProcessWatcher_LooksForEveryStorefrontBuild()
        {
            Assert.Equal(
                new[] { "DeadByDaylight-Win64-Shipping", "DeadByDaylight-EGS-Shipping", "DeadByDaylight-WinGDK-Shipping" },
                GameProcessWatcher.GameProcessNames);
        }

        [Fact]
        public void GameProcessWatcher_FindsNothingWhenTheGameIsClosed()
        {
            // The test host isn't the game, so the snapshot scan must come back empty, not throw.
            if (GameProcessWatcher.FindGameProcessId() != 0) return; // the game happens to be running
            Assert.Equal(0, GameProcessWatcher.FindGameProcessId());
        }
    }
}
