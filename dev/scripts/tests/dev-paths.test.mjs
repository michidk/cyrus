import { test } from 'node:test';
import assert from 'node:assert/strict';
import { developmentDirectory, nativeExecutable } from '../dev-paths.mjs';
import path from 'node:path';

test('native capture and build locations share configured developer storage', () => {
  const environment = {CYRUS_DEV_DIR: path.resolve('local state with spaces')};
  assert.equal(nativeExecutable(environment), path.join(developmentDirectory(environment), 'build-tools', 'native', 'cyrus'));
  environment.CYRUS_NATIVE_EXECUTABLE = path.resolve('retained binary');
  assert.equal(nativeExecutable(environment), environment.CYRUS_NATIVE_EXECUTABLE);
});
