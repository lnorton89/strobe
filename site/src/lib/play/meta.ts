/*
 * The meta controls on the /play page (D841): what the script worker needs to
 * resolve a `meta/` name, and where a script's control write goes.
 *
 * The engine holds the meta bank and resolves names itself (case, spaces, `_`
 * and `-` ignored, the names before D578 as aliases). The worker resolves
 * them too, with the same rules and the alias list the engine reports, so a
 * write to one component reads the right control's current value and a name
 * that reaches nothing is said once in the console, as in the native host.
 */

import type { ControlJson, Engine } from "@/lib/play/engine";
import { controlDims } from "@/lib/play/engine";
import type { ControlInfo, ControlWrite } from "@/lib/play/script-protocol";

/** The meta controls as the script worker takes controls: name, dims, group, aliases. */
export function metaInfo(meta: ControlJson[]): ControlInfo[] {
  return meta.map((control) => ({
    name: control.NAME,
    dims: controlDims(control.TYPE),
    group: control.UI_GROUP,
    aliases: control.ALIASES ?? [],
  }));
}

/** The engine calls a control write needs. */
type Writes = Pick<
  Engine,
  | "setControl"
  | "setControlNormalized"
  | "defaultControl"
  | "setMeta"
  | "setMetaNormalized"
  | "defaultMeta"
>;

/**
 * Applies a script's control write to the engine: to the meta bank for a
 * `meta/` name or `bank: "meta"`, else to the scene's controls. A randomize is
 * left alone, as before: the page has never applied one.
 */
export function applyWrite(engine: Writes, write: ControlWrite): void {
  const meta = write.bank === "meta";
  switch (write.op) {
    case "set": {
      const values = new Float32Array(write.values);
      if (meta) {
        if (write.normalized) engine.setMetaNormalized(write.name, values);
        else engine.setMeta(write.name, values);
      } else if (write.normalized) {
        engine.setControlNormalized(write.name, values);
      } else {
        engine.setControl(write.name, values);
      }
      return;
    }
    case "default":
      if (meta) engine.defaultMeta(write.name);
      else engine.defaultControl(write.name);
      return;
    case "randomize":
      return;
  }
}
