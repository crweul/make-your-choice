using System;
using System.Diagnostics;
using System.Threading;

namespace MakeYourChoice
{
    /// <summary>
    /// Tells the app when Dead by Daylight starts and stops, at close to zero cost.
    ///
    /// While the game isn't running it asks Windows every 5 seconds for processes with the game's
    /// executable names (measured: 1.6 ms and 7 KB per check with 224 processes running, about
    /// 0.03% of one core; a hand-written Toolhelp32 scan was slower). Once the game is found it
    /// waits on the game's process handle, so nothing polls at all until the game exits.
    /// </summary>
    public sealed class GameProcessWatcher : IDisposable
    {
        private const int PollIntervalMs = 5000;

        private readonly object _gate = new();
        private Timer _timer;
        private Process _game;
        private bool _running;
        private bool _disposed;

        /// <summary>Raised on a thread-pool thread whenever the game starts (true) or exits (false).</summary>
        public event Action<bool> RunningChanged;

        public bool IsRunning
        {
            get { lock (_gate) return _running; }
        }

        public void Start()
        {
            lock (_gate)
            {
                if (_disposed || _timer != null) return;
                _timer = new Timer(_ => Check(), null, 0, Timeout.Infinite);
            }
        }

        // Process names (executable names without ".exe") of the storefront builds.
        internal static readonly string[] GameProcessNames =
            Array.ConvertAll(GameInstalls.ExeNames, n => System.IO.Path.GetFileNameWithoutExtension(n));

        private void Check()
        {
            int pid = FindGameProcessId();
            bool changed;
            lock (_gate)
            {
                if (_disposed) return;
                if (pid != 0 && TryWatchExit(pid))
                {
                    changed = !_running;
                    _running = true;
                    // No more polling: the exit wait re-arms the timer.
                }
                else
                {
                    changed = _running != (pid != 0);
                    _running = pid != 0;
                    _timer?.Change(PollIntervalMs, Timeout.Infinite);
                }
            }
            if (changed) Raise(pid != 0);
        }

        // Wait for the game's exit on the thread pool (one registered wait, no polling thread).
        // Returns false when the handle can't be opened; the caller keeps polling instead.
        private bool TryWatchExit(int pid)
        {
            Process game = null;
            try
            {
                game = Process.GetProcessById(pid);
                game.EnableRaisingEvents = true;
                game.Exited += OnGameExited;
                if (game.HasExited)
                {
                    game.Exited -= OnGameExited;
                    game.Dispose();
                    return false;
                }
                _game = game;
                return true;
            }
            catch
            {
                game?.Dispose();
                return false;
            }
        }

        private void OnGameExited(object sender, EventArgs e)
        {
            lock (_gate)
            {
                if (_disposed) return;
                if (_game != null)
                {
                    _game.Exited -= OnGameExited;
                    _game.Dispose();
                    _game = null;
                }
                _running = false;
                // Look again right away: a relaunch (or the launcher handing over to the game) is
                // picked up without waiting a full interval.
                _timer?.Change(0, Timeout.Infinite);
            }
            Raise(false);
        }

        private void Raise(bool running)
        {
            try { RunningChanged?.Invoke(running); }
            catch { /* a subscriber's failure must not stop the watcher */ }
        }

        /// <summary>Process id of a running Dead by Daylight build, or 0.</summary>
        internal static int FindGameProcessId()
        {
            foreach (var name in GameProcessNames)
            {
                Process[] found;
                try { found = Process.GetProcessesByName(name); }
                catch { continue; }
                int pid = 0;
                foreach (var p in found)
                {
                    if (pid == 0) pid = p.Id;
                    p.Dispose();
                }
                if (pid != 0) return pid;
            }
            return 0;
        }

        public void Dispose()
        {
            lock (_gate)
            {
                if (_disposed) return;
                _disposed = true;
                _timer?.Dispose();
                _timer = null;
                if (_game != null)
                {
                    _game.Exited -= OnGameExited;
                    _game.Dispose();
                    _game = null;
                }
                _running = false;
            }
        }
    }
}
