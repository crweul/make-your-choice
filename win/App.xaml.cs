using System;
using System.Threading;
using System.Windows;

namespace MakeYourChoice
{
    public partial class App : Application
    {
        // Per-session names: this is a desktop/tray app, and Local\ avoids the ACL problems that
        // Global\ kernel objects can hit across user sessions.
        private const string InstanceMutexName = @"Local\MakeYourChoice.SingleInstance";
        private const string ActivateEventName = @"Local\MakeYourChoice.Activate";

        private Mutex _instanceMutex;
        private EventWaitHandle _activateEvent;
        private RegisteredWaitHandle _activateWait;
        private MainWindow _mainWindow;

        protected override void OnStartup(StartupEventArgs e)
        {
            // Create the activation event before the mutex so a second process can always signal
            // the primary once it observes the mutex. If the event can't be created, the mutex
            // still prevents duplicates; only the "restore from tray" convenience is lost.
            try
            {
                _activateEvent = new EventWaitHandle(false, EventResetMode.AutoReset, ActivateEventName);
            }
            catch
            {
                _activateEvent = null;
            }

            bool createdNew;
            try
            {
                _instanceMutex = new Mutex(initiallyOwned: true, InstanceMutexName, out createdNew);
            }
            catch (UnauthorizedAccessException)
            {
                // Fail open: an ACL problem must not stop the app from launching. The mutex is a
                // convenience, not a security boundary.
                createdNew = true;
                _instanceMutex = null;
            }

            if (!createdNew)
            {
                // Another instance owns the mutex. Ask it to restore from the tray, then exit
                // without creating a second window/tray icon.
                try { _activateEvent?.Set(); } catch { /* primary may be exiting */ }
                _instanceMutex?.Dispose();
                _instanceMutex = null;
                _activateEvent?.Dispose();
                _activateEvent = null;
                Shutdown();
                return;
            }

            if (_activateEvent != null)
            {
                _activateWait = ThreadPool.RegisterWaitForSingleObject(
                    _activateEvent,
                    OnActivateSignaled,
                    null,
                    Timeout.Infinite,
                    executeOnlyOnce: false);
            }

            base.OnStartup(e);

            // StartupUri was removed so the single-instance check happens before any window is
            // created. MainWindow's own ShutdownMode setting still controls tray/exit behavior.
            _mainWindow = new MainWindow();
            this.MainWindow = _mainWindow;
            _mainWindow.Show();
        }

        private void OnActivateSignaled(object state, bool timedOut)
        {
            if (timedOut || Dispatcher.HasShutdownStarted) return;
            try
            {
                Dispatcher.BeginInvoke((Action)(() => _mainWindow?.RestoreFromTray()));
            }
            catch
            {
                // Window/dispatcher is going away.
            }
        }

        protected override void OnExit(ExitEventArgs e)
        {
            _activateWait?.Unregister(null);
            _activateWait = null;

            _activateEvent?.Dispose();
            _activateEvent = null;

            if (_instanceMutex != null)
            {
                try { _instanceMutex.ReleaseMutex(); } catch { /* not owned */ }
                _instanceMutex.Dispose();
                _instanceMutex = null;
            }

            base.OnExit(e);
        }
    }
}
