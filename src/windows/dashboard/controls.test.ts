import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "vite";
import { expect, it, vi } from "vitest";
import { director, settings } from "./fixture.test-data";

// Native dialog focus, uncontrolled password inputs and WebGL teardown need a DOM.
// Keep the portable render/poll tests independent of a Chrome installation.
const chrome = "/usr/bin/google-chrome";
it.skipIf(!existsSync(chrome))(
  "requires explicit consent, drops submitted credentials and destroys the embedded Lab",
  async () => {
    const profile = await mkdtemp(join(tmpdir(), "dashboard-test-"));
    const server = await createServer({
      server: { port: 0, host: "127.0.0.1", strictPort: false, hmr: false, open: false },
    });
    const browser = spawn(
      chrome,
      [
        "--headless=new",
        "--no-first-run",
        "--disable-background-networking",
        "--remote-debugging-port=0",
        "--user-data-dir=" + profile,
        "about:blank",
      ],
      { stdio: "ignore" },
    );
    let socket: WebSocket | undefined;
    try {
      await server.listen();
      const port = await vi.waitFor(
        async () => (await readFile(join(profile, "DevToolsActivePort"), "utf8")).split("\n")[0],
        { timeout: 10000 },
      );
      const tabs = await (await fetch("http://127.0.0.1:" + port + "/json/list")).json();
      const ws = (socket = new WebSocket(
        tabs.find((t: { type: string }) => t.type === "page").webSocketDebuggerUrl,
      ));
      await once(ws, "open");
      let id = 0;
      // Issue one command at a time, ignoring unsolicited protocol events.
      function send(method: string, params: object) {
        return new Promise<unknown>((resolve, reject) => {
          const seq = ++id;
          ws.onmessage = ({ data }) => {
            const reply = JSON.parse(data);
            if (reply.id !== seq) return;
            if (reply.error || reply.result.exceptionDetails)
              reject(Error("Browser command failed: " + method));
            else resolve(reply.result.result?.value);
          };
          ws.send(JSON.stringify({ id: seq, method, params }));
        });
      }
      const evaluate = (expression: string) => send("Runtime.evaluate", { expression, returnByValue: true });
      const until = (expression: string) =>
        vi.waitFor(async () => expect(await evaluate(expression), expression).toBe(true), { timeout: 10000 });
      await send("Page.enable", {});
      await send("Page.addScriptToEvaluateOnNewDocument", {
        source: `
   window.isTauri=true;
   window.operations=[];
   const host=new Map(); let id=0; window.emit=name=>host.forEach(args=>{if(args.event===name)args.handler({})});
   const data={platform_kind:"linux_mock",app_info:{crates:[]},director_snapshot:${JSON.stringify(director)},settings:${JSON.stringify(settings)},
    spike_list_monitors:[],spike_status:{},spike_sample_presence:{},timeline:{task_runs:[],tool_calls:[]},
    memory_sql_query:{rows:[]},director_list_rules:[],backups:[],pet_packs_list:{available:[],rejected:[]}};
   window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:(_,id)=>host.delete(id)};
   window.__TAURI_INTERNALS__={transformCallback:fn=>fn,async invoke(name,args={}){
    if(name==="plugin:event|listen"){host.set(++id,args);return id}
    const op=args.command?.op??name;
    operations.push(op);
    if(op==="secret")throw Error(args.command.value);
    if(op==="factory_wipe")window.wipeCommand=args.command;
    return data[op]??null;
   }};
   window.go=n=>document.querySelectorAll("nav button")[n-1].click();
   window.fill=(selector,value)=>{
    const input=document.querySelector(selector);
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,value);
    input.dispatchEvent(new Event("input",{bubbles:true}));
   };
  `,
      });
      await send("Page.navigate", { url: server.resolvedUrls!.local[0] });
      await until('document.body?.innerText.includes("Linux Mock")');
      await evaluate("go(2)");
      await until('!!document.querySelector(".secret input")');
      await evaluate(
        'fill(".secret input","sensitive-test-input");document.querySelector(".secret").requestSubmit()',
      );
      await until('operations.includes("secret")&&!!document.querySelector("[role=alert]")');
      expect(await evaluate('document.querySelector(".secret input").value')).toBe("");
      expect(await evaluate('document.body.innerHTML.includes("sensitive-test-input")')).toBe(false);
      await evaluate("go(5)");
      await until('!!document.querySelector("main input[type=checkbox]:enabled")');
      await evaluate('document.querySelector("main input[type=checkbox]").click()');
      await until(
        '!!document.querySelector("dialog[open]")&&!operations.includes("director_set_lock_opt_in")',
      );
      await evaluate('document.querySelector("dialog[open] .urgent").click()');
      await until('operations.includes("director_set_lock_opt_in")');
      await evaluate("go(7)");
      await until('!!document.querySelector(".lab canvas")');
      await evaluate('emit("main-hidden")');
      await until('!document.querySelector("canvas")');
      await evaluate('emit("main-shown")');
      await until('!!document.querySelector(".lab canvas")');
      await evaluate("go(8)");
      await until('!document.querySelector("canvas")&&!!document.querySelector("#wipe")');
      await evaluate('document.querySelector("#wipe button").click()');
      for (const word of ["delete", "DELETE ", " DELETE"]) {
        await evaluate(
          'fill("[name=confirmation]",' +
            JSON.stringify(word) +
            ');document.querySelector("#wipe form").requestSubmit()',
        );
        await until('document.querySelector("#wipe .urgent").disabled&&!window.wipeCommand');
      }
      await evaluate('fill("[name=confirmation]","DELETE")');
      await until('!document.querySelector("#wipe .urgent").disabled');
      await evaluate(
        'document.querySelector("[name=delete_skills]").click();document.querySelector("#wipe .urgent").click()',
      );
      await until("!!window.wipeCommand");
      expect(await evaluate("wipeCommand")).toEqual({
        op: "factory_wipe",
        confirmation: "DELETE",
        delete_pets: false,
        delete_skills: true,
      });
    } finally {
      socket?.close();
      if (browser.exitCode === null && browser.kill()) await once(browser, "exit");
      await server.close();
      await rm(profile, { recursive: true, force: true, maxRetries: 4 });
    }
  },
  45000,
);
