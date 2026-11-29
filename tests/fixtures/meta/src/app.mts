import fs from 'node:fs';

/** Makes a file read-only, through a descriptor opened for reading */
export function protect(file: string): void {
  const fd = fs.openSync(file, 'r');
  // pawtrail: fs.write {out}/** -- makes the output read-only
  fs.fchmodSync(fd, 0o444);
  fs.closeSync(fd);
}

/** Sets a file's times; no annotation */
export function touch(file: string): void {
  fs.utimesSync(file, new Date(0), new Date(0));
}
