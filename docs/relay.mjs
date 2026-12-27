// Local CONNECT relay: Chromium -> 127.0.0.1:3129 -> VM egress proxy.
// Chromium cannot use the VM egress proxy directly (proxy auth), so this
// relay forwards CONNECT to the upstream proxy with Proxy-Authorization.
// Upstream credentials come from the environment (HTTPS_PROXY) and are
// NEVER logged. Careful: bytes buffered before the upstream 200 are
// forwarded exactly once, after the tunnel is established (the double-write
// bug from the first REAL-mode run).
// Copied from the Phase 0 verification setup (/tmp/relay.mjs, lost in a
// runtime restart); kept here durably so the gate can be re-run.
import net from 'node:net';

const upstream = new URL(process.env.HTTPS_PROXY || process.env.https_proxy || '');
if (!upstream.hostname) { console.error('relay: no HTTPS_PROXY in env'); process.exit(1); }
const auth = 'Basic ' + Buffer.from(
  decodeURIComponent(upstream.username) + ':' + decodeURIComponent(upstream.password)
).toString('base64');

const server = net.createServer((client) => {
  let buf = Buffer.alloc(0);
  let upstreamSock = null;
  let connected = false;
  client.on('data', (chunk) => {
    if (connected && upstreamSock) { upstreamSock.write(chunk); return; }
    buf = Buffer.concat([buf, chunk]);
    const end = buf.indexOf('\r\n\r\n');
    if (end === -1) return;
    const head = buf.subarray(0, end).toString();
    const m = head.match(/^CONNECT\s+(\S+)\s+HTTP\/1\.1/i);
    if (!m) { client.end('HTTP/1.1 400 Bad Request\r\n\r\n'); return; }
    const target = m[1];
    const rest = buf.subarray(end + 4); // bytes after CONNECT headers; forward once, after 200
    buf = Buffer.alloc(0);
    upstreamSock = net.connect(Number(upstream.port || 3128), upstream.hostname, () => {
      upstreamSock.write(`CONNECT ${target} HTTP/1.1\r\nHost: ${target}\r\nProxy-Authorization: ${auth}\r\n\r\n`);
    });
    let upBuf = Buffer.alloc(0);
    let upDone = false;
    upstreamSock.on('data', (d) => {
      if (upDone) { client.write(d); return; }
      upBuf = Buffer.concat([upBuf, d]);
      const e2 = upBuf.indexOf('\r\n\r\n');
      if (e2 === -1) return;
      const respHead = upBuf.subarray(0, e2).toString();
      if (!respHead.includes('200')) {
        client.end('HTTP/1.1 502 Bad Gateway\r\n\r\n');
        upstreamSock.destroy();
        return;
      }
      upDone = true;
      connected = true;
      client.write('HTTP/1.1 200 Connection Established\r\n\r\n');
      if (rest.length) upstreamSock.write(rest);
      const tail = upBuf.subarray(e2 + 4);
      if (tail.length) client.write(tail);
    });
    upstreamSock.on('error', () => client.destroy());
    upstreamSock.on('close', () => { if (!connected) client.destroy(); });
  });
  client.on('error', () => { upstreamSock?.destroy(); });
  client.on('close', () => upstreamSock?.destroy());
});
server.listen(3129, '127.0.0.1', () => console.log('relay listening on 127.0.0.1:3129'));
