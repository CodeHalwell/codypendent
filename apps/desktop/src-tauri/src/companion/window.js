// Optional labels only. Never switch the capture target or read text fields.
function run(args) {
  const pid = Number(args[0]);
  const controls = [];
  const proc = Application("System Events").applicationProcesses.whose({ unixId: pid })()[0];
  const window = proc.windows[0];
  const title = window.name();
  for (const control of window.entireContents().slice(0, 120)) {
    try {
      const role = control.role();
      if (["AXButton", "AXCheckBox", "AXMenuButton", "AXRadioButton", "AXTabGroup"].includes(role)) {
        controls.push([role, String(control.name() || control.description() || "").slice(0, 120)]);
      }
    } catch {}
  }
  return JSON.stringify({ title, controls });
}
