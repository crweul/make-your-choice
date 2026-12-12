using System;

namespace MakeYourChoice
{
    /// <summary>
    /// The choices for how often server status is fetched from Dead by Queue (Options). Dead by
    /// Queue measures queue times about every 19 minutes and region status once an hour, so a faster
    /// poll only notices its updates sooner; it can't make the data itself newer.
    /// </summary>
    public static class PollIntervals
    {
        public const int DefaultSeconds = 30;

        public static readonly int[] Seconds = { 30, 60, 120, 300, 600 };

        public static readonly string[] Labels =
        {
            "Every 30 seconds (default)",
            "Every minute",
            "Every 2 minutes",
            "Every 5 minutes",
            "Every 10 minutes",
        };

        /// <summary>
        /// Snap any stored value to the nearest choice. Older versions allowed any number of seconds
        /// (5 and up); anything at or below 30 becomes 30, and a tie picks the longer interval.
        /// </summary>
        public static int Normalize(int seconds)
        {
            if (seconds <= Seconds[0]) return Seconds[0];
            int best = Seconds[0];
            foreach (var choice in Seconds)
            {
                if (Math.Abs(choice - seconds) <= Math.Abs(best - seconds)) best = choice;
            }
            return best;
        }

        public static int IndexOf(int seconds) => Array.IndexOf(Seconds, Normalize(seconds));

        public static int FromIndex(int index) =>
            index >= 0 && index < Seconds.Length ? Seconds[index] : DefaultSeconds;
    }
}
