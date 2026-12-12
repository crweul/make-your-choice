using System;

namespace MakeYourChoice
{
    // How the Servers list is sorted. Persisted by name in config.yaml, so these values are part
    // of the settings format: renaming one makes existing configs fall back to Default.
    internal enum SortMode
    {
        Default,
        KillerQueue,
        SurvivorQueue,
        Ping,
    }

    /// <summary>
    /// Converts the persisted/config and ComboBox forms of <see cref="SortMode"/>. Kept separate
    /// from MainWindow so the parsing rules can be unit-tested without creating a WPF window.
    /// </summary>
    internal static class SortModePersistence
    {
        public static SortMode Parse(string value)
        {
            if (string.IsNullOrWhiteSpace(value))
                return SortMode.Default;

            var trimmed = value.Trim();

            // Persisted values are enum names only. Compare against each name instead of using
            // Enum.TryParse, which also accepts numeric strings ("2") and comma-separated
            // combinations such as "Default,Ping" (which happens to equal Ping). Either would
            // silently restore a sort the user never picked.
            foreach (var mode in Enum.GetValues<SortMode>())
            {
                if (string.Equals(trimmed, mode.ToString(), StringComparison.OrdinalIgnoreCase))
                    return mode;
            }

            return SortMode.Default;
        }

        public static string Serialize(SortMode mode) => mode.ToString();

        public static int ToIndex(SortMode mode) => mode switch
        {
            SortMode.KillerQueue => 1,
            SortMode.SurvivorQueue => 2,
            SortMode.Ping => 3,
            _ => 0,
        };

        public static SortMode FromIndex(int index) => index switch
        {
            1 => SortMode.KillerQueue,
            2 => SortMode.SurvivorQueue,
            3 => SortMode.Ping,
            _ => SortMode.Default,
        };
    }
}
