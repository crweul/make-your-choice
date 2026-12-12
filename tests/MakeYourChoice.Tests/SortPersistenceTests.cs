using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// Sort settings are persisted by name in config.yaml and restored into the ComboBox by index.
    /// These tests pin both mappings so a renamed value or reordered item shows up here instead of
    /// silently changing a user's saved sort after an update.
    /// </summary>
    public sealed class SortPersistenceTests
    {
        [Theory]
        [InlineData("Default", 0)]
        [InlineData("KillerQueue", 1)]
        [InlineData("SurvivorQueue", 2)]
        [InlineData("Ping", 3)]
        public void Parse_KnownNames(string value, int expected)
        {
            Assert.Equal((SortMode)expected, SortModePersistence.Parse(value));
        }

        [Theory]
        [InlineData("ping", 3)]
        [InlineData("PING", 3)]
        [InlineData("killerqueue", 1)]
        [InlineData("  SurvivorQueue  ", 2)]
        public void Parse_IsCaseInsensitiveAndTrims(string value, int expected)
        {
            Assert.Equal((SortMode)expected, SortModePersistence.Parse(value));
        }

        [Theory]
        [InlineData(null)]
        [InlineData("")]
        [InlineData("   ")]
        [InlineData("Latency")]     // retired/unknown name
        [InlineData("PingQueue")]   // near miss
        [InlineData("0")]           // numeric strings are not persisted names
        [InlineData("2")]
        [InlineData("99")]
        [InlineData("Default,Ping")]              // comma-combined names are not persisted values
        [InlineData("KillerQueue,SurvivorQueue")] // (this combination equals the defined value Ping)
        public void Parse_MissingUnknownNumericOrCombinedFallsBackToDefault(string value)
        {
            Assert.Equal(SortMode.Default, SortModePersistence.Parse(value));
        }

        [Fact]
        public void Serialize_UsesNameAndRoundTrips()
        {
            foreach (var mode in new[]
                     {
                         SortMode.Default,
                         SortMode.KillerQueue,
                         SortMode.SurvivorQueue,
                         SortMode.Ping,
                     })
            {
                Assert.Equal(mode.ToString(), SortModePersistence.Serialize(mode));
                Assert.Equal(mode, SortModePersistence.Parse(SortModePersistence.Serialize(mode)));
            }
        }

        [Theory]
        [InlineData((int)SortMode.Default, 0)]
        [InlineData((int)SortMode.KillerQueue, 1)]
        [InlineData((int)SortMode.SurvivorQueue, 2)]
        [InlineData((int)SortMode.Ping, 3)]
        public void ToIndex_MatchesComboItemOrder(int mode, int expected)
        {
            Assert.Equal(expected, SortModePersistence.ToIndex((SortMode)mode));
        }

        [Theory]
        [InlineData(0, (int)SortMode.Default)]
        [InlineData(1, (int)SortMode.KillerQueue)]
        [InlineData(2, (int)SortMode.SurvivorQueue)]
        [InlineData(3, (int)SortMode.Ping)]
        public void FromIndex_MatchesComboItemOrder(int index, int expected)
        {
            Assert.Equal((SortMode)expected, SortModePersistence.FromIndex(index));
        }

        [Fact]
        public void IndexAndModeRoundTrip()
        {
            foreach (var mode in new[]
                     {
                         SortMode.Default,
                         SortMode.KillerQueue,
                         SortMode.SurvivorQueue,
                         SortMode.Ping,
                     })
            {
                Assert.Equal(mode, SortModePersistence.FromIndex(SortModePersistence.ToIndex(mode)));
            }
        }

        [Theory]
        [InlineData(-1)]
        [InlineData(4)]
        [InlineData(int.MaxValue)]
        public void FromIndex_OutOfRangeFallsBackToDefault(int index)
        {
            Assert.Equal(SortMode.Default, SortModePersistence.FromIndex(index));
        }

        [Fact]
        public void ToIndex_UndefinedModeFallsBackToDefault()
        {
            Assert.Equal(0, SortModePersistence.ToIndex((SortMode)99));
        }
    }
}
