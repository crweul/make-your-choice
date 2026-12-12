using System;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using System.Net.NetworkInformation;
using System.Linq;

namespace MakeYourChoice
{
    public class TrafficSniffer : IDisposable
    {
        private const int GamePortMin = 7777;
        private const int GamePortMax = 7820;
        private const int IpHeaderMinLength = 20;
        private const int UdpHeaderLength = 8;
        // A persistent receive error must not turn the worker into a tight CPU loop.
        private const int ReceiveErrorBackoffMs = 100;

        // Network changes (Wi-Fi switch, VPN, DHCP renew) are coalesced for this long before the
        // sniffer checks whether its address still exists.
        private const int NetworkSettleMs = 2000;

        // One capture: its own socket, buffer and stop flag, so a quick Stop/Start (the game
        // watcher does this) can never share state with a worker that is still winding down.
        private sealed class Capture
        {
            public Socket Socket;
            public Thread Thread;
            public readonly byte[] Buffer = new byte[65535];
            public byte[] LocalAddress; // the bound IPv4 address, for the packet direction check
            public volatile bool Stopped;
        }

        private readonly object _gate = new();
        private Capture _capture;
        private bool _wanted;        // Start() was called and Stop() wasn't
        private bool _errorShown;    // errors are shown once per run, not on every retry
        private Timer _networkSettleTimer;

        // (remoteIp, remotePort, localPort)
        public event Action<string, int, int> TrafficDetected;
        public IPAddress ListeningIP { get; private set; }

        /// <summary>True while a capture is running.</summary>
        public bool IsRunning
        {
            get { lock (_gate) return _capture != null; }
        }

        /// <summary>
        /// Start capturing. Idempotent. Keeps itself running afterwards: when the PC's address
        /// changes (another network, a VPN, a DHCP renew) the capture moves to the new address, and
        /// a start that failed because there was no network yet is retried once there is one.
        /// </summary>
        public void Start()
        {
            lock (_gate)
            {
                if (_wanted) return;
                _wanted = true;
                NetworkChange.NetworkAddressChanged += OnNetworkAddressChanged;
                StartCapture();
            }
        }

        private void OnNetworkAddressChanged(object sender, EventArgs e)
        {
            lock (_gate)
            {
                if (!_wanted) return;
                _networkSettleTimer ??= new Timer(_ => OnNetworkSettled(), null, Timeout.Infinite, Timeout.Infinite);
                _networkSettleTimer.Change(NetworkSettleMs, Timeout.Infinite);
            }
        }

        private void OnNetworkSettled()
        {
            lock (_gate)
            {
                if (!_wanted) return;
                var localIp = GetLocalIP();
                if (_capture != null && localIp != null && localIp.Equals(ListeningIP)) return; // unchanged
                StopCapture();
                if (localIp != null) StartCapture(localIp);
            }
        }

        // Errors can come from a network change on a thread-pool thread, and a dialog must neither
        // open off the UI thread nor block while _gate is held, so it is posted to the UI.
        private void ShowErrorOnce(string message)
        {
            if (_errorShown) return;
            _errorShown = true;
            var dispatcher = System.Windows.Application.Current?.Dispatcher;
            if (dispatcher == null) return;
            dispatcher.BeginInvoke((Action)(() =>
                Dialogs.Show(null, message, "Error", System.Windows.MessageBoxButton.OK, System.Windows.MessageBoxImage.Error)));
        }

        // Caller holds _gate.
        private void StartCapture(IPAddress localIp = null)
        {
            if (_capture != null) return;

            localIp ??= GetLocalIP();
            if (localIp == null)
            {
                // No network yet: OnNetworkAddressChanged starts the capture once there is one.
                ShowErrorOnce("Sniffer Error: Could not find a valid local IPv4 address with an active gateway.");
                return;
            }

            ListeningIP = localIp;

            Socket socket = null;
            try
            {
                socket = new Socket(AddressFamily.InterNetwork, SocketType.Raw, ProtocolType.IP);

                // SIO_RCVALL REQUIRES binding to a specific local IP (not IPAddress.Any)
                socket.Bind(new IPEndPoint(localIp, 0));

                // SIO_RCVALL = 0x98000001
                byte[] inValue = new byte[] { 1, 0, 0, 0 };
                byte[] outValue = new byte[] { 0, 0, 0, 0 };
                try
                {
                    socket.IOControl(IOControlCode.ReceiveAll, inValue, outValue);
                }
                catch (SocketException)
                {
                    // This often happens if not running as admin or on some specific network setups
                    socket.Dispose();
                    ShowErrorOnce("Sniffer Error: Could not set IOControl ReceiveAll. Ensure you are running as Administrator.");
                    return;
                }

                var capture = new Capture { Socket = socket, LocalAddress = localIp.GetAddressBytes() };
                socket = null; // owned by the capture now
                var thread = new Thread(() => Listen(capture)) { IsBackground = true, Name = "Traffic sniffer" };
                capture.Thread = thread;
                _capture = capture;
                thread.Start();
            }
            catch (Exception ex)
            {
                // Never leave a half-configured raw socket behind after a failed start.
                var failed = _capture;
                _capture = null;
                try { failed?.Socket?.Close(); } catch { /* best effort */ }
                try { socket?.Dispose(); } catch { /* best effort */ }
                ShowErrorOnce($"Sniffer failed to start: {ex.Message}\n\nEnsure you are running as Administrator.");
            }
        }

        private IPAddress GetLocalIP()
        {
            // 1. Try to find the interface with a gateway (Primary Internet adapter)
            var interfaces = NetworkInterface.GetAllNetworkInterfaces()
                .Where(ni => ni.OperationalStatus == OperationalStatus.Up &&
                             ni.NetworkInterfaceType != NetworkInterfaceType.Loopback &&
                             !ni.Description.ToLower().Contains("virtual") &&
                             !ni.Description.ToLower().Contains("pseudo") &&
                             !ni.Description.ToLower().Contains("vmware") &&
                             !ni.Description.ToLower().Contains("vbox") &&
                             !ni.Description.ToLower().Contains("hyper-v") &&
                             !ni.Name.ToLower().Contains("wsl"))
                .ToList();

            foreach (var ni in interfaces)
            {
                var props = ni.GetIPProperties();
                if (props.GatewayAddresses.Any())
                {
                    var addr = props.UnicastAddresses
                        .FirstOrDefault(ip => ip.Address.AddressFamily == AddressFamily.InterNetwork);
                    if (addr != null) return addr.Address;
                }
            }

            // 2. Fallback to any active non-loopback IPv4
            foreach (var ni in interfaces)
            {
                var addr = ni.GetIPProperties().UnicastAddresses
                    .FirstOrDefault(ip => ip.Address.AddressFamily == AddressFamily.InterNetwork);
                if (addr != null) return addr.Address;
            }

            return null;
        }

        private void Listen(Capture capture)
        {
            var socket = capture.Socket;
            var buffer = capture.Buffer;

            while (!capture.Stopped)
            {
                try
                {
                    int received = socket.Receive(buffer);
                    if (received <= 0)
                    {
                        Thread.Sleep(ReceiveErrorBackoffMs);
                        continue;
                    }

                    ParsePacket(buffer, received, capture.LocalAddress);
                }
                catch (ObjectDisposedException)
                {
                    break; // Stop() closed the socket
                }
                catch (SocketException) when (capture.Stopped)
                {
                    break;
                }
                catch
                {
                    if (capture.Stopped) break;
                    // Transient socket errors (or a malformed frame slipping past the parser) must
                    // not make this loop retry instantly and peg a CPU core.
                    Thread.Sleep(ReceiveErrorBackoffMs);
                }
            }
        }

        private void ParsePacket(byte[] buffer, int length, byte[] local)
        {
            if (!TryParseGamePacket(buffer.AsSpan(0, length), out var remoteIp, out var remotePort, out var localPort, local))
                return;

            // A subscriber exception must not terminate the capture loop.
            try
            {
                TrafficDetected?.Invoke(remoteIp, remotePort, localPort);
            }
            catch
            {
                /* keep sniffing */
            }
        }

        /// <summary>
        /// Parse one IPv4/UDP packet and recognize a Dead by Daylight game-server port. Returns
        /// false for IPv6, malformed/truncated packets, non-first fragments, non-UDP protocols, and
        /// traffic outside the game port range. Kept static and pure so it can be unit-tested
        /// without an elevated raw socket.
        ///
        /// When <paramref name="localAddress"/> (our IPv4 address) is given, the direction comes from
        /// the ADDRESSES and only the REMOTE port has to be a game port, and LAN/private peers are
        /// rejected. Deciding by port alone misread outbound packets from a local port in the range
        /// (e.g. another game hosting on 7777) as inbound, reporting our own LAN IP as the server.
        /// </summary>
        internal static bool TryParseGamePacket(
            ReadOnlySpan<byte> buffer,
            out string remoteIp,
            out int remotePort,
            out int localPort,
            ReadOnlySpan<byte> localAddress = default)
        {
            remoteIp = null;
            remotePort = 0;
            localPort = 0;

            if (buffer.Length < IpHeaderMinLength) return false;

            // IPv4 only. The socket is AddressFamily.InterNetwork; nevertheless, never interpret
            // an IPv6 header (version 6) as if it were IPv4.
            if ((buffer[0] >> 4) != 4) return false;

            int ipHeaderLength = (buffer[0] & 0x0F) * 4;
            if (ipHeaderLength < IpHeaderMinLength) return false;
            if (buffer.Length < ipHeaderLength + UdpHeaderLength) return false;

            int totalLength = (buffer[2] << 8) | buffer[3];
            if (totalLength < ipHeaderLength + UdpHeaderLength) return false;

            // A raw socket can hand back a buffer larger than the IP datagram. Use the smaller
            // length and reject anything that does not contain a complete UDP header.
            int packetLength = Math.Min(buffer.Length, totalLength);
            if (packetLength < ipHeaderLength + UdpHeaderLength) return false;

            if (buffer[9] != 17) return false; // UDP

            // Only the first fragment carries the UDP header. Non-first fragments would make the
            // bytes at ipHeaderLength look like ports and produce false detections.
            int fragmentField = (buffer[6] << 8) | buffer[7];
            if ((fragmentField & 0x1FFF) != 0) return false;
            bool moreFragments = (fragmentField & 0x2000) != 0;

            // UDP Header starts after the IP header (which may include options).
            int srcPort = (buffer[ipHeaderLength] << 8) | buffer[ipHeaderLength + 1];
            int dstPort = (buffer[ipHeaderLength + 2] << 8) | buffer[ipHeaderLength + 3];
            int udpLength = (buffer[ipHeaderLength + 4] << 8) | buffer[ipHeaderLength + 5];
            if (udpLength < UdpHeaderLength) return false;
            // On a first fragment the UDP length describes the whole reassembled datagram, so it
            // can legitimately exceed this fragment's payload; only reject that on a complete packet.
            if (!moreFragments && udpLength > packetLength - ipHeaderLength) return false;

            bool isSourceInRange = srcPort >= GamePortMin && srcPort <= GamePortMax;
            bool isDestInRange = dstPort >= GamePortMin && dstPort <= GamePortMax;
            if (!isSourceInRange && !isDestInRange) return false;

            if (localAddress.Length == 4)
            {
                bool outbound = buffer.Slice(12, 4).SequenceEqual(localAddress);
                bool inbound = buffer.Slice(16, 4).SequenceEqual(localAddress);
                if (outbound == inbound) return false; // not our traffic, or loopback

                var peer = buffer.Slice(outbound ? 16 : 12, 4);
                int peerPort = outbound ? dstPort : srcPort;
                if (peerPort < GamePortMin || peerPort > GamePortMax) return false;
                if (!IsPublicAddress(peer[0], peer[1])) return false; // DBD servers are never on the LAN

                remoteIp = $"{peer[0]}.{peer[1]}.{peer[2]}.{peer[3]}";
                remotePort = peerPort;
                localPort = outbound ? srcPort : dstPort;
                return true;
            }

            ReadOnlySpan<byte> remoteAddress;
            if (isSourceInRange)
            {
                // Inbound from a server: remote = source, our local port = destination.
                remoteAddress = buffer.Slice(12, 4);
                remotePort = srcPort;
                localPort = dstPort;
            }
            else
            {
                // Outbound to a server: remote = destination, our local port = source.
                remoteAddress = buffer.Slice(16, 4);
                remotePort = dstPort;
                localPort = srcPort;
            }

            remoteIp = $"{remoteAddress[0]}.{remoteAddress[1]}.{remoteAddress[2]}.{remoteAddress[3]}";
            return true;
        }

        internal static bool IsPublicAddress(byte a, byte b)
        {
            if (a == 0 || a == 10 || a == 127 || a >= 224) return false;      // this-net, private, loopback, multicast/reserved
            if (a == 169 && b == 254) return false;                           // link-local
            if (a == 172 && b >= 16 && b <= 31) return false;                 // private
            if (a == 192 && b == 168) return false;                           // private
            if (a == 100 && b >= 64 && b <= 127) return false;                // carrier-grade NAT
            return true;
        }

        /// <summary>Stop capturing and stop following network changes.</summary>
        public void Stop()
        {
            lock (_gate)
            {
                if (_wanted)
                {
                    _wanted = false;
                    NetworkChange.NetworkAddressChanged -= OnNetworkAddressChanged;
                }
                _networkSettleTimer?.Dispose();
                _networkSettleTimer = null;
                StopCapture();
            }
        }

        // Caller holds _gate.
        private void StopCapture()
        {
            var capture = _capture;
            _capture = null;
            if (capture == null) return;

            capture.Stopped = true;
            try { capture.Socket?.Close(); } catch { /* best effort */ }
            var thread = capture.Thread;
            if (thread != null && thread != Thread.CurrentThread)
            {
                try { thread.Join(250); } catch { /* best effort */ }
            }
        }

        public void Dispose()
        {
            Stop();
        }
    }
}
