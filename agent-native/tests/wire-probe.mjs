// Raw wire probe: speak engine.io/socket.io by hand against a socket.io
// server so failures are visible byte-by-byte.
import WebSocket from 'ws';

const url = process.argv[2] || 'ws://127.0.0.1:3000/socket.io/?EIO=4&transport=websocket';
const ws = new WebSocket(url);

const auth = { code: 'PROBE1', info: { kind: 'native', name: 'RawProbe' } };

ws.on('open', () => {
  console.log('[open]');
  const pkt = '40/agent,' + JSON.stringify(auth);
  console.log('[send]', pkt);
  ws.send(pkt);
});
ws.on('message', (data, isBinary) => {
  if (isBinary) {
    console.log('[binary]', data.length, 'bytes');
  } else {
    console.log('[recv]', data.toString());
  }
});
ws.on('close', (code, reason) => {
  console.log('[close]', code, reason.toString());
  process.exit(0);
});
ws.on('error', (e) => console.log('[error]', e.message));

setTimeout(() => { console.log('[timeout]'); process.exit(1); }, 5000);
