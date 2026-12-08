import assert from "node:assert/strict";
import test from "node:test";
import {
  describeRunningSnipsy,
  parsePsProcesses,
  parseWindowsProcesses,
} from "../lib/running-snipsy.mjs";

test("parses one or many Windows Snipsy processes", () => {
  assert.deepEqual(parseWindowsProcesses(""), []);
  assert.deepEqual(
    parseWindowsProcesses('{"ProcessId":12,"ExecutablePath":"C:\\\\a\\\\snipsy.exe"}'),
    [{ pid: 12, path: "C:\\a\\snipsy.exe" }],
  );
  assert.deepEqual(
    parseWindowsProcesses('[{"ProcessId":1,"ExecutablePath":null},{"ProcessId":2,"ExecutablePath":"x"}]'),
    [{ pid: 1, path: "unknown" }, { pid: 2, path: "x" }],
  );
});

test("matches only the snipsy binary in ps output", () => {
  const stdout = [
    "  101 /Applications/Snipsy.app/Contents/MacOS/snipsy",
    "  102 /usr/bin/node",
    "  103 /tmp/snipsy-drill/notsnipsy",
  ].join("\n");
  assert.deepEqual(parsePsProcesses(stdout), [
    { pid: 101, path: "/Applications/Snipsy.app/Contents/MacOS/snipsy" },
  ]);
});

test("names the running pid and path", () => {
  assert.equal(
    describeRunningSnipsy([{ pid: 7, path: "C:\\snipsy.exe" }]),
    "another Snipsy is running (pid 7, path C:\\snipsy.exe); close it first",
  );
});
