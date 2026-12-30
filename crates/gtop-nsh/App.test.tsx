// What the Rust tests cannot see: the options of the window and the TSX key strip. The
// app as a whole runs in the Rust tests, on a fixture in place of the machine.
import { expect, open, test } from "nsh/test";
import { windowOptions } from "./ui/window";

test("the window does not get smaller than its three slots need", () => {
  expect(windowOptions.defaultSize).toEqual({ width: 1480, height: 930 });
  expect(windowOptions.minSize).toEqual({ width: 1200, height: 720 });
});

test("the key strip shows each keycap, what it does and the operation status", async () => {
  const app = await open("./ui/KeyStripFixture.tsx");
  for (const text of ["ESC", "close", "F", "search", "Process stopped."]) {
    expect(app.shows(text)).toBe(true);
  }
});
