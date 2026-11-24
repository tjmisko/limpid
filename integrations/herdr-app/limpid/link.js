import { run } from "herdr";

export function handleLink({ link, source }) {
  if (link.kind !== "file" || !link.path || source.machine) return "pass";
  run("pane.split", { pane: source.pane, direction: "right", mod: "limpid", props: { page: link.path } });
  return "handled";
}
