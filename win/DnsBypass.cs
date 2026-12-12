using System;
using System.Collections.Generic;
using System.Net;
using System.Runtime.InteropServices;

namespace MakeYourChoice
{
    /// <summary>
    /// DNS lookups that ignore the hosts file.
    ///
    /// Universal Redirect resolves the chosen region's endpoints and writes those IPs into the hosts
    /// file for every region. Resolving through the normal resolver (Dns.GetHostAddresses) reads the
    /// hosts file first, so once a redirect (or a Gatekeep 0.0.0.0 block) is in place, the next
    /// redirect gets the OLD answer back — switching Tokyo -> US East kept everyone on Tokyo (#5),
    /// and a region that Gatekeep had blocked resolved to 0.0.0.0. DnsQuery with
    /// DNS_QUERY_NO_HOSTS_FILE asks real DNS instead.
    /// </summary>
    internal static class DnsBypass
    {
        private const ushort DNS_TYPE_A = 0x0001;
        private const uint DNS_QUERY_BYPASS_CACHE = 0x00000008;
        private const uint DNS_QUERY_NO_HOSTS_FILE = 0x00000040;
        private const int DnsFreeRecordList = 1;

        [DllImport("dnsapi.dll", EntryPoint = "DnsQuery_W", CharSet = CharSet.Unicode, ExactSpelling = true)]
        private static extern int DnsQuery(string name, ushort type, uint options, IntPtr extra,
            out IntPtr results, IntPtr reserved);

        [DllImport("dnsapi.dll")]
        private static extern void DnsRecordListFree(IntPtr recordList, int freeType);

        // Leading fields of DNS_RECORDW; the A-record payload (IP4_ADDRESS) follows them.
        [StructLayout(LayoutKind.Sequential)]
        private struct DnsRecordHeader
        {
            public IntPtr pNext;
            public IntPtr pName;
            public ushort wType;
            public ushort wDataLength;
            public uint Flags;
            public uint dwTtl;
            public uint dwReserved;
        }

        /// <summary>
        /// IPv4 addresses for <paramref name="host"/> from DNS, skipping the hosts file and the
        /// resolver cache. Throws when the lookup fails or returns no usable address.
        /// </summary>
        public static IPAddress[] GetHostAddresses(string host)
        {
            int status = DnsQuery(host, DNS_TYPE_A, DNS_QUERY_NO_HOSTS_FILE | DNS_QUERY_BYPASS_CACHE,
                IntPtr.Zero, out var list, IntPtr.Zero);
            if (status != 0)
                throw new InvalidOperationException($"DNS lookup for {host} failed (error {status}).");

            var addresses = new List<IPAddress>();
            try
            {
                int dataOffset = Marshal.SizeOf<DnsRecordHeader>();
                for (var p = list; p != IntPtr.Zero;)
                {
                    var rec = Marshal.PtrToStructure<DnsRecordHeader>(p);
                    // The answer chain can also hold CNAME records; only A records carry an address.
                    if (rec.wType == DNS_TYPE_A)
                    {
                        // IP4_ADDRESS is stored in network byte order, which is what IPAddress(long) expects.
                        uint raw = unchecked((uint)Marshal.ReadInt32(p, dataOffset));
                        var ip = new IPAddress(raw);
                        if (!IPAddress.Any.Equals(ip) && !IPAddress.IsLoopback(ip))
                            addresses.Add(ip);
                    }
                    p = rec.pNext;
                }
            }
            finally
            {
                if (list != IntPtr.Zero) DnsRecordListFree(list, DnsFreeRecordList);
            }

            if (addresses.Count == 0)
                throw new InvalidOperationException($"DNS returned no usable address for {host}.");
            return addresses.ToArray();
        }
    }
}
