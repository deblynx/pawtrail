import dgram from 'node:dgram';

/** Sends one datagram to host:port */
export function ping(port: number, host: string): Promise<void> {
  // pawtrail: net 127.0.0.1:* -- pings the local service only
  const socket = dgram.createSocket('udp4');
  return new Promise((resolve) => {
    socket.on('error', () => (socket.close(), resolve()));
    socket.send('ping', port, host, () => (socket.close(), resolve()));
  });
}

/** The same through a connected socket */
export function pingConnected(port: number, host: string): Promise<void> {
  // pawtrail: net 127.0.0.1:* -- pings the local service only
  const socket = dgram.createSocket('udp4');
  return new Promise((resolve) => {
    socket.on('error', () => (socket.close(), resolve()));
    socket.connect(port, host, (err) => (err ? (socket.close(), resolve()) : socket.send('ping', () => (socket.close(), resolve()))));
  });
}
