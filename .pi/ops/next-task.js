// Run exactly one ops task with a fresh limpid-ops agent, evaluate it, and
// commit only when the evaluator passes. Load with:
//
//   const src = await tools.read({ path: "/home/tjmisko/Projects/limpid/.pi/ops/next-task.js" });
//   return await eval(src);
//
// State lives in .pi/ops/state.json. Run this once per task.
(async () => {
  const root = "/home/tjmisko/Projects/limpid";
  const statePath = `${root}/.pi/ops/state.json`;
  const state = JSON.parse(await tools.read({ path: statePath }));
  const shq = (s) => "'" + s.replace(/'/g, "'\\''") + "'";
  const save = async () =>
    tools.write({ path: statePath, content: JSON.stringify(state, null, 2) + "\n" });

  const ids = Object.keys(state.tasks).sort();
  const id = ids.find((key) => {
    const t = state.tasks[key];
    return (
      t.status === "pending" &&
      (t.deps || []).every((dep) => state.tasks[dep] && state.tasks[dep].status === "done")
    );
  });

  if (!id) {
    const blocked = ids.filter((key) => state.tasks[key].status === "blocked");
    return { finished: blocked.length === 0, blocked, state };
  }

  const task = state.tasks[id];
  const taskPath = `${root}/ops/${task.file}`;
  const taskText = await tools.read({ path: taskPath });
  const titleMatch = taskText.match(/^#\s+\d+\s+(.*)$/m);
  const title = titleMatch ? titleMatch[1].trim() : task.title;

  task.status = "running";
  task.attempts = (task.attempts || 0) + 1;
  task.lastFailure = null;
  await save();

  const common = `Repository: ${root}\nTask file: ${taskPath}\n\n${taskText}`;
  const retry = task.previousFailure
    ? `\nThe previous attempt failed evaluation:\n${task.previousFailure}\n`
    : "";

  let impl;
  try {
    impl = await tools.subagent({
      agent: "limpid-ops",
      agentScope: "project",
      confirmProjectAgents: false,
      cwd: root,
      task: `${common}\n${retry}\nImplement this task now. Run its targeted tests and clippy, then report.`,
    });
  } catch (error) {
    task.status = "pending";
    task.previousFailure = String(error);
    task.lastFailure = String(error);
    if (task.attempts >= 2) task.status = "blocked";
    await save();
    return { task: id, phase: task.phase, status: task.status, error: String(error), attempts: task.attempts };
  }

  const evalRun = await tools.bash({
    command: `cd ${shq(root)} && bash scripts/ops-eval --task ${id}`,
    timeout: 3600,
  });

  if (evalRun.exit_code !== 0) {
    const tail = evalRun.output.slice(-6000);
    task.status = task.attempts >= 2 ? "blocked" : "pending";
    task.previousFailure = `ops-eval failed (exit ${evalRun.exit_code}):\n${tail}`;
    task.lastFailure = task.previousFailure;
    await save();
    return {
      task: id,
      phase: task.phase,
      title,
      status: task.status,
      attempts: task.attempts,
      implementer: impl,
      evalExit: evalRun.exit_code,
      evalOutput: tail,
    };
  }

  const review = await tools.subagent({
    agent: "limpid-eval",
    agentScope: "project",
    confirmProjectAgents: false,
    cwd: root,
    task: `${common}\nThe implementer reported:\n${impl}\n\nAn automated quick eval passed. Evaluate the task now and report.`,
  });

  const verdict = (review.match(/^VERDICT:\s*(pass|fail)/m) || [])[1] || "fail";
  if (verdict !== "pass") {
    task.status = task.attempts >= 2 ? "blocked" : "pending";
    task.previousFailure = `Evaluator rejected the task:\n${review}`;
    task.lastFailure = task.previousFailure;
    await save();
    return {
      task: id,
      phase: task.phase,
      title,
      status: task.status,
      attempts: task.attempts,
      implementer: impl,
      review,
    };
  }

  const message = `feat(ops-${id}): ${title}`;
  const commit = await tools.bash({
    command: `cd ${shq(root)} && git add -A && git commit -m ${shq(message)}`,
    timeout: 120,
  });
  const sha = await tools.bash({ command: `cd ${shq(root)} && git rev-parse --short HEAD`, timeout: 20 });

  task.status = "done";
  task.commit = sha.output.trim();
  task.previousFailure = null;
  task.lastFailure = null;
  await save();

  const phaseTasks = ids.filter((key) => state.tasks[key].phase === task.phase);
  const phaseComplete = phaseTasks.every((key) => state.tasks[key].status === "done");
  const allDone = ids.every((key) => state.tasks[key].status === "done");

  return {
    task: id,
    phase: task.phase,
    title,
    status: "done",
    attempts: task.attempts,
    commit: task.commit,
    implementer: impl,
    review,
    phaseComplete,
    allDone,
    next: ids.find((key) => state.tasks[key].status === "pending") || null,
  };
})()
