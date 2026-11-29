// Mock ScreenLink server for transport conformance tests.
//
// Uses the same socket.io version as production (resolved from the repo
// root node_modules) with a fast ping cycle so the Rust client's
// ping/reconnect behavior is exercised in seconds instead of minutes.
//
// Wire behavior under test:
//   * auth middleware (handshake auth object round-trip + rejection)
//   * JSON events both ways
//   * binary attachments both ways (Buffer payloads)
//   * server-initiated hard disconnect (`kill`) -> client reconnects
//   * namespace disconnect (`ns-disconnect`) -> client must NOT reconnect
//
// Prints `READY <port>` once listening, then stays silent on stdout.

import { createServer } from 'node:http';
import { Server } from 'socket.io';

const httpServer = createServer();
const io = new Server(httpServer, {
  pingInterval: 200, // fast cycle for tests (production: 20000)
  pingTimeout: 400,
  maxPayload: 1_000_000,
  cors: { origin: '*' },
});

const nsp = io.of('/agent');

nsp.use((socket, next) => {
  const auth = socket.handshake.auth || {};
  if (auth.reject === true) {
    return next(new Error('mock rejection for test'));
  }
  next();
});

nsp.on('connection', (socket) => {
  // Echo the handshake auth so the test can verify the wire-level
  // auth object survived the namespace CONNECT packet.
  socket.emit('agent:ready', {
    authEcho: socket.handshake.auth,
    serverPid: process.pid,
  });

  // JSON round-trip.
  socket.on('hello', (payload) => {
    socket.emit('echo:hello', payload);
  });

  // Client -> server binary: the payload arrives with the Buffer
  // reassembled; echo it back as a server -> client binary event.
  socket.on('bin', (payload) => {
    const got = payload && payload.blob ? payload.blob : null;
    socket.emit('echo:bin', {
      size: got ? got.length : -1,
      firstByte: got && got.length ? got[0] : null,
      blob: got || Buffer.from([]),
    });
  });

  // Forced transport close (drops the WS without a namespace DISCONNECT
  // packet): the client must reconnect. Note socket.disconnect(true) is NOT
  // usable here — it sends `41/agent` first, which by socket.io semantics
  // makes the client stop reconnecting entirely.
  socket.on('kill', () => socket.client.conn.close());

  // Namespace-level disconnect: the client must stop reconnecting
  // (socket.io semantics).
  socket.on('ns-disconnect', () => socket.disconnect());

  let connectCount = 0;
  socket.on('count-connects', () => {
    connectCount += 1;
    socket.emit('echo:count', connectCount);
  });
});

// Server-initiated binary event right after a client asks for it.
nsp.on('connection', (socket) => {
  socket.on('srv-bin', () => {
    socket.emit('srv:bin', {
      marker: 'server-binary',
      blob: Buffer.from([0xde, 0xad, 0xbe, 0xef, 0x00, 0x42]),
    });
  });
});

httpServer.listen(0, '127.0.0.1', () => {
  const { port } = httpServer.address();
  console.log(`READY ${port}`);
});

process.on('SIGTERM', () => process.exit(0));
