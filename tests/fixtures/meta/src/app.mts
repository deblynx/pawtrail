import fs from 'node:fs';

/** Makes a file read-only, through a descriptor opened for reading */
export function protect(file: string): void {
  const fd = fs.openSync(file, 'r');
  fs.fchmodSync(fd, 0o444);
  fs.closeSync(fd);
}

/** Sets a file's times */
export function touch(file: string): void {
  fs.utimesSync(file, new Date(0), new Date(0));
}
