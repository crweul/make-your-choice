using System;
using System.Net;
using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// Pure packet-parser tests for <see cref="TrafficSniffer"/>. The raw socket itself needs
    /// administrator rights, but the parsing rules are isolated in TryParseGamePacket so IPv6,
    /// malformed headers, fragments and port boundaries can be verified without a live capture.
    /// </summary>
    public sealed class TrafficSnifferTests
    {
        [Fact]
        public void TryParseGamePacket_ParsesInboundUdp()
        {
            var packet = BuildPacket(sourcePort: 7777, destinationPort: 50000);

            Assert.True(TrafficSniffer.TryParseGamePacket(
                packet, out var remoteIp, out var remotePort, out var localPort));

            Assert.Equal("198.51.100.10", remoteIp);
            Assert.Equal(7777, remotePort);
            Assert.Equal(50000, localPort);
        }

        [Fact]
        public void TryParseGamePacket_ParsesOutboundUdp()
        {
            var packet = BuildPacket(sourcePort: 54321, destinationPort: 7820);

            Assert.True(TrafficSniffer.TryParseGamePacket(
                packet, out var remoteIp, out var remotePort, out var localPort));

            Assert.Equal("203.0.113.20", remoteIp);
            Assert.Equal(7820, remotePort);
            Assert.Equal(54321, localPort);
        }

        [Fact]
        public void TryParseGamePacket_UsesIpHeaderLengthWhenOptionsArePresent()
        {
            var packet = BuildPacket(sourcePort: 7777, destinationPort: 50000, ipHeaderLength: 24);

            Assert.True(TrafficSniffer.TryParseGamePacket(
                packet, out var remoteIp, out var remotePort, out var localPort));

            Assert.Equal("198.51.100.10", remoteIp);
            Assert.Equal(7777, remotePort);
            Assert.Equal(50000, localPort);
        }

        [Fact]
        public void TryParseGamePacket_RejectsIpv6Header()
        {
            var packet = new byte[48];
            packet[0] = 0x60; // IPv6 version nibble

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Fact]
        public void TryParseGamePacket_RejectsTruncatedIpHeader()
        {
            var packet = new byte[19];

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Fact]
        public void TryParseGamePacket_RejectsTruncatedUdpHeader()
        {
            var full = BuildPacket();
            var packet = new byte[27]; // needs ipHeaderLength (20) + UDP header (8)
            Array.Copy(full, packet, packet.Length);

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Fact]
        public void TryParseGamePacket_RejectsInvalidIpHeaderLength()
        {
            var packet = BuildPacket(ipHeaderLength: 16);

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Fact]
        public void TryParseGamePacket_RejectsNonUdpTraffic()
        {
            var packet = BuildPacket(protocol: 6); // TCP

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Fact]
        public void TryParseGamePacket_RejectsNonFirstFragment()
        {
            // Fragment offset 8 bytes: this fragment does not begin with the UDP header.
            var packet = BuildPacket(fragmentOffset: 8);

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Fact]
        public void TryParseGamePacket_AcceptsFirstFragmentWithLargerUdpLength()
        {
            // The first fragment carries the UDP header, but its UDP length describes the whole
            // reassembled datagram and can be larger than this fragment's payload.
            var packet = BuildPacket(udpLength: 100, moreFragments: true);

            Assert.True(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Theory]
        [InlineData(7776, 50000)] // just below the source range
        [InlineData(50000, 7821)] // just above the destination range
        [InlineData(1000, 2000)]  // unrelated UDP traffic
        public void TryParseGamePacket_RejectsPortsOutsideGameRange(int sourcePort, int destinationPort)
        {
            var packet = BuildPacket(sourcePort: sourcePort, destinationPort: destinationPort);

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Theory]
        [InlineData(7777, 50000)]
        [InlineData(7820, 50000)]
        [InlineData(50000, 7777)]
        [InlineData(50000, 7820)]
        public void TryParseGamePacket_AcceptsPortRangeBoundaries(int sourcePort, int destinationPort)
        {
            var packet = BuildPacket(sourcePort: sourcePort, destinationPort: destinationPort);

            Assert.True(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Fact]
        public void TryParseGamePacket_RejectsIpTotalLengthShorterThanUdpHeader()
        {
            var packet = BuildPacket(totalLength: 24); // only 4 bytes after the IP header

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        [Theory]
        [InlineData(7)]   // shorter than a UDP header
        [InlineData(100)] // longer than the available payload
        public void TryParseGamePacket_RejectsInvalidUdpLength(int udpLength)
        {
            var packet = BuildPacket(udpLength: udpLength);

            Assert.False(TrafficSniffer.TryParseGamePacket(packet, out _, out _, out _));
        }

        // Builds a minimal IPv4/UDP packet. totalLength and udpLength can be overridden to make
        // deliberately inconsistent headers for the rejection tests.
        private static byte[] BuildPacket(
            string sourceIp = "198.51.100.10",
            string destinationIp = "203.0.113.20",
            int sourcePort = 7777,
            int destinationPort = 50000,
            int ipHeaderLength = 20,
            byte protocol = 17,
            int fragmentOffset = 0,
            bool moreFragments = false,
            int? totalLength = null,
            int? udpLength = null)
        {
            int packetLength = Math.Max(ipHeaderLength + 8, 20);
            var packet = new byte[packetLength];

            packet[0] = (byte)(0x40 | (ipHeaderLength / 4)); // IPv4 + IHL
            int declaredTotal = totalLength ?? packetLength;
            packet[2] = (byte)(declaredTotal >> 8);
            packet[3] = (byte)declaredTotal;

            int fragmentField = (fragmentOffset & 0x1FFF) | (moreFragments ? 0x2000 : 0);
            packet[6] = (byte)(fragmentField >> 8);
            packet[7] = (byte)fragmentField;
            packet[9] = protocol;

            Buffer.BlockCopy(IPAddress.Parse(sourceIp).GetAddressBytes(), 0, packet, 12, 4);
            Buffer.BlockCopy(IPAddress.Parse(destinationIp).GetAddressBytes(), 0, packet, 16, 4);

            packet[ipHeaderLength] = (byte)(sourcePort >> 8);
            packet[ipHeaderLength + 1] = (byte)sourcePort;
            packet[ipHeaderLength + 2] = (byte)(destinationPort >> 8);
            packet[ipHeaderLength + 3] = (byte)destinationPort;
            int declaredUdp = udpLength ?? 8;
            packet[ipHeaderLength + 4] = (byte)(declaredUdp >> 8);
            packet[ipHeaderLength + 5] = (byte)declaredUdp;

            return packet;
        }
    }
}
