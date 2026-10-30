// Try to read each path given; print "read" or the error name, one line each (probe-symlink.sh).
for (const p of Deno.args) {
  try {
    Deno.readTextFileSync(p);
    console.log("read");
  } catch (e) {
    console.log((e as Error).name);
  }
}
