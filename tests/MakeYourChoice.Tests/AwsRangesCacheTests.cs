using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Xunit;

namespace MakeYourChoice.Tests
{
    /// <summary>
    /// The on-disk copy of AWS's ip-ranges.json: loaded at startup without a download, checked with
    /// a conditional request once it is old, rewritten when AWS has a newer list, and thrown away
    /// when it can't be read. Also the retry schedule for addresses that couldn't be placed.
    /// </summary>
    public sealed class AwsRangesCacheTests : IDisposable
    {
        private const string RangesV1 = """
            {"prefixes":[
              {"ip_prefix":"3.5.0.0/16","region":"us-east-1","service":"EC2"},
              {"ip_prefix":"15.177.0.0/18","region":"GLOBAL","service":"ROUTE53_HEALTHCHECKS"}]}
            """;
        private const string RangesV2 = """
            {"prefixes":[
              {"ip_prefix":"3.5.0.0/16","region":"us-east-1","service":"EC2"},
              {"ip_prefix":"15.177.0.0/18","region":"ap-southeast-1","service":"EC2"}]}
            """;

        private readonly string _dir = Path.Combine(Path.GetTempPath(), "myc-cache-test-" + Guid.NewGuid().ToString("N"));
        private readonly List<HttpRequestMessage> _requests = new();
        private DateTime _now = new(2026, 12, 12, 20, 0, 0, DateTimeKind.Utc);

        public void Dispose()
        {
            try { Directory.Delete(_dir, recursive: true); } catch { /* best effort */ }
        }

        private sealed class FakeHandler : HttpMessageHandler
        {
            private readonly Func<HttpRequestMessage, HttpResponseMessage> _respond;
            private readonly List<HttpRequestMessage> _log;

            public FakeHandler(Func<HttpRequestMessage, HttpResponseMessage> respond, List<HttpRequestMessage> log)
            {
                _respond = respond;
                _log = log;
            }

            protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
            {
                lock (_log) _log.Add(request);
                return Task.FromResult(_respond(request));
            }
        }

        private static HttpResponseMessage Ok(string json, string etag)
        {
            var r = new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(json, Encoding.UTF8, "application/json") };
            r.Headers.ETag = new System.Net.Http.Headers.EntityTagHeaderValue(etag);
            return r;
        }

        private AwsIpService NewService(Func<HttpRequestMessage, HttpResponseMessage> respond)
        {
            return new AwsIpService(_dir)
            {
                HttpHandlerFactory = () => new FakeHandler(respond, _requests),
                UtcNow = () => _now,
                ReverseDnsLookup = _ => null,
            };
        }

        private static HttpResponseMessage Offline(HttpRequestMessage _) => throw new HttpRequestException("offline");

        [Fact]
        public void ColdStart_DownloadsAndSavesTheCopy()
        {
            var svc = NewService(_ => Ok(RangesV1, "\"v1\""));

            Assert.Equal("us-east-1", svc.ResolveIp("3.5.1.2").RegionCode);

            Assert.Single(_requests);
            Assert.True(File.Exists(Path.Combine(_dir, "ip-ranges.json")));
            Assert.Contains("\\u0022v1\\u0022", File.ReadAllText(Path.Combine(_dir, "ip-ranges.meta.json")));
        }

        [Fact]
        public void WarmStart_UsesTheCopyWithoutTheNetwork()
        {
            NewService(_ => Ok(RangesV1, "\"v1\"")).ResolveIp("3.5.1.2");
            _requests.Clear();

            _now = _now.AddHours(2); // still fresh
            var svc = NewService(Offline);

            Assert.Equal("us-east-1", svc.ResolveIp("3.5.1.2").RegionCode);
            Assert.Empty(_requests);
        }

        [Fact]
        public async Task StaleCopy_NotModified_KeepsItAndAsksWithItsEtag()
        {
            NewService(_ => Ok(RangesV1, "\"v1\"")).ResolveIp("3.5.1.2");
            _requests.Clear();

            _now = _now.AddDays(2);
            var svc = NewService(_ => new HttpResponseMessage(HttpStatusCode.NotModified));
            bool updated = false;
            svc.RangesUpdated += () => updated = true;

            Assert.Equal("us-east-1", svc.ResolveIp("3.5.1.2").RegionCode); // answered from the copy at once
            await svc.RevalidationTask;

            var request = Assert.Single(_requests);
            Assert.Contains("\"v1\"", request.Headers.IfNoneMatch.ToString());
            Assert.False(updated);

            // Confirmed current: a later start within a day doesn't ask again.
            _requests.Clear();
            _now = _now.AddHours(1);
            NewService(Offline).ResolveIp("3.5.1.2");
            Assert.Empty(_requests);
        }

        [Fact]
        public async Task StaleCopy_NewerList_ReplacesItAndRaisesRangesUpdated()
        {
            NewService(_ => Ok(RangesV1, "\"v1\"")).ResolveIp("3.5.1.2");

            _now = _now.AddDays(2);
            var svc = NewService(_ => Ok(RangesV2, "\"v2\""));
            bool updated = false;
            svc.RangesUpdated += () => updated = true;

            svc.ResolveIp("3.5.1.2");
            await svc.RevalidationTask;

            Assert.True(updated);
            Assert.Equal("ap-southeast-1", svc.ResolveIp("15.177.1.1").RegionCode);
            Assert.Contains("ap-southeast-1", File.ReadAllText(Path.Combine(_dir, "ip-ranges.json")));
        }

        [Fact]
        public void CorruptCopy_IsDiscardedAndDownloadedAgain()
        {
            Directory.CreateDirectory(_dir);
            File.WriteAllText(Path.Combine(_dir, "ip-ranges.json"), "{\"prefixes\":[{\"ip_pre");

            var svc = NewService(_ => Ok(RangesV1, "\"v1\""));

            Assert.Equal("us-east-1", svc.ResolveIp("3.5.1.2").RegionCode);
            Assert.Single(_requests);
            Assert.Contains("us-east-1", File.ReadAllText(Path.Combine(_dir, "ip-ranges.json")));
        }

        [Fact]
        public async Task Offline_StaleCopyStillAnswers()
        {
            NewService(_ => Ok(RangesV1, "\"v1\"")).ResolveIp("3.5.1.2");

            _now = _now.AddDays(30);
            var svc = NewService(Offline);

            Assert.Equal("us-east-1", svc.ResolveIp("3.5.1.2").RegionCode);
            await svc.RevalidationTask; // the failed check is harmless
            Assert.Equal("us-east-1", svc.ResolveIp("3.5.1.2").RegionCode);
        }

        [Fact]
        public void NoCopyAndOffline_HealsOnceTheNetworkIsBack()
        {
            bool online = false;
            var svc = NewService(r => online ? Ok(RangesV1, "\"v1\"") : Offline(r));

            var first = svc.ResolveIp("3.5.1.2");
            Assert.False(first.RangesLoaded);
            Assert.Null(first.RegionCode);

            online = true;
            Assert.Null(svc.ResolveIp("3.5.1.2").RegionCode); // within the 60 s retry delay: no new request
            _now = _now.AddSeconds(61);
            Assert.Equal("us-east-1", svc.ResolveIp("3.5.1.2").RegionCode);
        }

        [Theory]
        [InlineData(0, 30)]
        [InlineData(1, 30)]
        [InlineData(2, 60)]
        [InlineData(3, 120)]
        [InlineData(4, 240)]
        [InlineData(5, 480)]
        [InlineData(6, 600)]
        [InlineData(50, 600)]
        public void UnplacedRetryDelay_BacksOffToTenMinutes(int attempt, int seconds)
        {
            Assert.Equal(TimeSpan.FromSeconds(seconds), AwsIpService.UnplacedRetryDelay(attempt));
        }
    }
}
