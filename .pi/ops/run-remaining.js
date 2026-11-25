// Run next-task.js until every task is done or one blocks.
// Retries a pending task once; restarts the host after task 19.
//
//   const src = await tools.read({ path: "/home/tjmisko/Projects/limpid/.pi/ops/run-remaining.js" });
//   return await eval(src);
(async () => {
  const root = "/home/tjmisko/Projects/limpid";
  const next = await tools.read({ path: `${root}/.pi/ops/next-task.js` });
  const log = [];
  const tries = {};

  for (let i = 0; i < 20; i++) {
    const r = await eval(next);
    if (!r.task) {
      log.push({ finished: r.finished, blocked: r.blocked });
      break;
    }
    log.push({ task: r.task, status: r.status, commit: r.commit, attempts: r.attempts });
    console.log(`task ${r.task}: ${r.status}${r.commit ? " " + r.commit : ""}`);

    if (r.status === "blocked") {
      log.push({ stopped: r.task, implementer: r.implementer, review: r.review });
      break;
    }
    if (r.status === "pending") {
      tries[r.task] = (tries[r.task] || 0) + 1;
      if (tries[r.task] > 1) {
        log.push({ stopped: r.task, review: r.review });
        break;
      }
      continue;
    }
    if (r.status === "done" && r.task === "19") {
      const out = await tools.bash({
        command: `cd ${root} && scripts/ops-redeploy --restart-host`,
        timeout: 1200,
      });
      log.push({ redeploy: out.exit_code, tail: out.output.slice(-1500) });
      if (out.exit_code !== 0) break;
    }
    if (r.allDone) break;
  }
  return log;
})();
