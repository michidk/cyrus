// Local developer data is configurable and independent of the source checkout.
import { homedir } from 'node:os';
import { existsSync, realpathSync } from 'node:fs';
import path from 'node:path';

// Resolve an existing prefix so aliases stay identical on the host and in Docker.
function canonicalPath(filename) {
  let prefix = path.resolve(filename);
  const suffix = [];
  while (!existsSync(prefix) && path.dirname(prefix) !== prefix) {
    suffix.unshift(path.basename(prefix));
    prefix = path.dirname(prefix);
  }
  return path.join(realpathSync(prefix), ...suffix);
}

export function developmentDirectory(environment = process.env) {
  const cache = environment.XDG_CACHE_HOME || path.join(homedir(), '.cache');
  return canonicalPath(environment.CYRUS_DEV_DIR || path.join(cache, 'cyrus', 'dev'));
}

export function nativeExecutable(environment = process.env) {
  return canonicalPath(environment.CYRUS_NATIVE_EXECUTABLE
    || path.join(developmentDirectory(environment), 'build-tools', 'native', 'cyrus'));
}
