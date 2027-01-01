import { useEffect, useLayoutEffect, useRef, useState } from "react";
import * as ipc from "../../ipc";
import { type PetId, petLabels } from "../../engine3d/types";
import { Icon, PetAvatar, PetCrestIcon } from "../shared/icons";
import { verification, runStatus } from "../shared/labels";
import { useSpeech } from "../shared/useSpeech";
import { userMessage } from "../shared/errors";
import { PushToTalk } from "./ptt";
import "./spotlight.css";

const decisions = [
  ["approve_once", "单次允许"],
  ["approve_rule", "以后同类自动允许"],
  ["reject", "拒绝"],
] as const;
const suggestions = ["30分钟后提醒我喝水", "站起来活动一下", "记住我的偏好"];
const sources = { agent: "AI 助手", mcp: "外部工具", skill: "本地技能", scheduler: "定时任务" };
export function ApprovalCard({
  prompt,
  choose,
}: {
  prompt: ipc.ApprovalPrompt;
  choose: (action: ipc.Approval) => void;
}) {
  const args = prompt.argument_summary;
  const values =
    args && typeof args === "object"
      ? Object.values(args).filter((x) => typeof x === "string" || typeof x === "number")
      : [];
  return (
    <section className="approval">
      <strong>需要你的授权 · L2</strong>
      <p>
        {sources[prompt.source]}（{prompt.principal}）申请调用 {prompt.tool_id}。
      </p>
      {!!values.length && <p>请求内容 · {values.join("、")}</p>}
      <p>{prompt.risk_explanation}</p>
      <small>自动允许将记住这个来源、工具和授权范围。请先核对详情。</small>
      <details>
        <summary>详情</summary>授权范围 · {prompt.target_scope}
        <pre>{JSON.stringify(args, null, 2)}</pre>
      </details>
      <div className="spot-actions">
        {decisions.map(([action, label]) => (
          <button
            className={action === "approve_once" ? "primary" : ""}
            key={action}
            type="button"
            onClick={() => choose(action)}
          >
            {label}
          </button>
        ))}
      </div>
    </section>
  );
}
type Finished = Extract<ipc.Reply, { kind: "finished" }>;
type Pending = Extract<ipc.Reply, { kind: "awaiting_permission" }>;
type Message =
  | { id: number; input: string }
  | { id: number; reply: Finished; pet: PetId }
  | { id: number; notice: string };
function companionId(id: unknown): PetId {
  return id === "gengar" || id === "maple" ? id : "pikachu";
}
function responseText(reply: Finished) {
  const out = reply.output;
  return out && typeof out === "object" && "text" in out && typeof out.text === "string"
    ? out.text
    : reply.message;
}
export function ResultCard({
  reply,
  status,
  speaking,
  speak,
  pet = "pikachu",
  blocked = false,
}: {
  reply: Finished;
  status: ipc.VoiceStatus | null;
  speaking: boolean;
  speak: (text: string) => void;
  pet?: PetId;
  blocked?: boolean;
}) {
  const text = responseText(reply);
  return (
    <div className="reply" data-pet={pet}>
      <PetAvatar pet={pet} />
      <div>
        <div className="bubble">{text}</div>
        {reply.fallback_notice && <p className="notice">{reply.fallback_notice}</p>}
        <div className="spot-actions">
          <small>
            {runStatus[reply.status]}
            {reply.verification_class &&
              reply.verification_class !== "not_applicable" &&
              " · " + verification[reply.verification_class]}
          </small>
          <button
            type="button"
            disabled={blocked || (status?.tts !== "Ready" && !speaking)}
            onClick={() => speak(text)}
          >
            {speaking
              ? "停止朗读"
              : status?.tts === "Ready"
                ? "朗读"
                : status?.tts === "Disabled"
                  ? "朗读已关闭"
                  : "朗读未配置"}
          </button>
          <details>
            <summary>详情</summary>
            <small>
              {reply.status} · {reply.verification_class ?? "无核验记录"}
            </small>
            {reply.evidence && <p>核验依据 · {reply.evidence}</p>}
            {reply.output != null && text === reply.message && (
              <pre>{JSON.stringify(reply.output, null, 2)}</pre>
            )}
          </details>
        </div>
      </div>
    </div>
  );
}
export function Spotlight() {
  const [input, setInput] = useState("");
  const [history, setHistory] = useState<Message[]>([]);
  const [pending, ask] = useState<Pending>();
  const [voice, setVoice] = useState<ipc.VoiceStatus | null>(null);
  const [level, setLevel] = useState<number | null>(null);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const bar = useRef<HTMLDivElement>(null),
    field = useRef<HTMLInputElement>(null),
    log = useRef<HTMLDivElement>(null);
  const generation = useRef(0),
    voiceGen = useRef(0);
  const ptt = useRef<PushToTalk | null>(null);
  const fail = (e: unknown) => setError(userMessage(e, "请求未完成，请检查连接后重试。"));
  const voiceFailure = (e: unknown) => {
    setError(userMessage(e, "语音暂时不可用，可以直接打字。"));
    field.current?.focus({ preventScroll: true });
  };
  const { speaking, play } = useSpeech(voiceFailure);
  const pet = companionId(voice?.active_pet_id);
  const locked = !!busy || !!pending || level !== null || !!speaking;
  function append(item: Message) {
    setHistory((old) => [...old.slice(-23), item]);
  }
  async function refresh() {
    const id = ++voiceGen.current;
    try {
      const next = await ipc.voiceStatus();
      if (id === voiceGen.current) setVoice(next);
      return next;
    } catch (e) {
      if (id === voiceGen.current) {
        setVoice(null);
        fail(e);
      }
    }
  }
  function reset() {
    generation.current++;
    voiceGen.current++;
    ptt.current?.release(false);
    ask(undefined);
    setBusy("");
    setError("");
    void play();
  }
  function cancel() {
    reset();
    void ipc.cancelRun().catch(fail);
  }
  useLayoutEffect(() => {
    if (log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [history, pending, busy, error]);
  useEffect(() => {
    const resetScroll = () => {
      document.documentElement.scrollTop = 0;
      document.body.scrollTop = 0;
    };
    let lastHeight = 0;
    let lastDpr = 0;
    const syncHeight = () => {
      if (!bar.current) return;
      resetScroll();
      const goal = Math.max(72, Math.min(540, Math.ceil(bar.current.getBoundingClientRect().height)));
      const dpr = window.devicePixelRatio || 1;
      if (goal === lastHeight && dpr === lastDpr) return;
      lastHeight = goal;
      lastDpr = dpr;
      void ipc.spotlightHeight(goal, dpr).catch(fail);
    };
    const show = () => {
      resetScroll();
      field.current?.focus({ preventScroll: true });
      syncHeight();
      void refresh();
    };
    const close = () => {
      cancel();
      void ipc.hideSpotlight().catch(fail);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing) close();
    };
    const up = () => ptt.current?.release();
    const abort = () => ptt.current?.release(false);
    const hidden = () => {
      if (document.hidden) abort();
    };
    ptt.current = new PushToTalk(
      setLevel,
      async (pcm) => {
        const id = ++generation.current;
        setBusy("正在识别");
        try {
          const transcript = await ipc.transcribePttPcm(pcm);
          if (id !== generation.current) return;
          if (!transcript) throw Error("语音识别未配置");
          setInput(transcript);
          field.current?.focus({ preventScroll: true });
        } catch (e) {
          if (id === generation.current) voiceFailure(e);
        } finally {
          if (id === generation.current) setBusy("");
        }
      },
      voiceFailure,
    );
    const observe = new ResizeObserver(syncHeight);
    observe.observe(bar.current!);
    const shown = ipc.onHost("spotlight", "spotlight-shown", show);
    const emergency = ipc.onHost("spotlight", "spotlight-emergency", reset);
    window.addEventListener("keydown", key);
    window.addEventListener("blur", close);
    window.addEventListener("resize", syncHeight);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", abort);
    document.addEventListener("visibilitychange", hidden);
    show();
    return () => {
      generation.current++;
      voiceGen.current++;
      abort();
      shown();
      emergency();
      observe.disconnect();
      window.removeEventListener("keydown", key);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", syncHeight);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", abort);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);
  async function run(task: () => Promise<ipc.Reply | null>) {
    const id = ++generation.current;
    setError("");
    setBusy("正在处理");
    try {
      const result = await task();
      if (id !== generation.current) return;
      if (!result) throw Error("预览模式未连接桌面服务");
      const next = await refresh();
      if (id !== generation.current) return;
      ask(result.kind === "awaiting_permission" ? result : undefined);
      if (result.kind === "finished")
        append({ id, pet: companionId(next?.active_pet_id ?? pet), reply: result });
      if (result.kind === "deduplicated")
        append({
          id,
          notice:
            "重复请求，未再次执行 · " + (result.status === "pending" ? "等待处理" : runStatus[result.status]),
        });
    } catch (e) {
      if (id === generation.current) fail(e);
    } finally {
      if (id === generation.current) {
        setBusy("");
        field.current?.focus({ preventScroll: true });
      }
    }
  }
  function submit(value: string) {
    const text = value.trim();
    if (!text || locked) return;
    append({ id: ++generation.current, input: text });
    setInput("");
    void run(() => ipc.submitPrompt(text));
  }
  function hold() {
    if (locked) return;
    setError("");
    if (voice?.asr !== "Ready") {
      setError("可以直接打字，或在「AI 与语音」中配置语音识别。");
      field.current?.focus({ preventScroll: true });
      return;
    }
    void ptt.current?.start();
  }
  return (
    <div className="spotlight" ref={bar}>
      {!!history.length && (
        <div className="history-tools">
          <button
            disabled={locked}
            onClick={() => {
              setHistory([]);
              setError("");
              field.current?.focus({ preventScroll: true });
            }}
          >
            清空
          </button>
        </div>
      )}
      <div className="conversation" ref={log} aria-live="polite">
        {history.map((item) =>
          "input" in item ? (
            <div key={item.id} className="bubble user">
              {item.input}
            </div>
          ) : "notice" in item ? (
            <small key={item.id}>{item.notice}</small>
          ) : (
            <ResultCard
              key={item.id}
              pet={item.pet}
              reply={item.reply}
              status={voice}
              speaking={speaking === String(item.id)}
              blocked={!!busy || !!pending || level !== null || (!!speaking && speaking !== String(item.id))}
              speak={(text) => {
                setError("");
                void (speaking ? play() : play(String(item.id), text));
              }}
            />
          ),
        )}
        {pending && !busy && (
          <ApprovalCard
            prompt={pending.prompt}
            choose={(action) => void run(() => ipc.resolveApproval(pending.run_id, action))}
          />
        )}
        {error && (
          <p role="alert" className="notice">
            {error}
          </p>
        )}
        {busy && <p>{busy}…</p>}
      </div>
      {!history.length && !locked && (
        <div className="suggestions">
          {suggestions.map((text) => (
            <button key={text} onClick={() => submit(text)}>
              {text}
            </button>
          ))}
        </div>
      )}
      {level !== null && (
        <div className="recording" role="status">
          <span className="audio-bars" aria-hidden="true">
            {[0.35, 0.8, 1, 0.6, 0.4].map((scale) => (
              <i
                key={scale}
                style={{ transform: "scaleY(" + (0.16 + 0.84 * Math.min(1, level * 4) * scale) + ")" }}
              />
            ))}
          </span>
          正在录音，松开识别 · 最长 30 秒{voice?.remote && " · 将上传到远程服务，可能计费"}
        </div>
      )}
      <form
        className="spot-bar"
        data-pet={pet}
        onSubmit={(e) => {
          e.preventDefault();
          submit(input);
        }}
      >
        <PetCrestIcon pet={pet} />
        <input
          aria-label="快捷对话"
          ref={field}
          value={input}
          placeholder={"跟" + petLabels[pet] + "说点什么…"}
          readOnly={!!busy || !!pending || level !== null}
          onChange={(e) => setInput(e.target.value)}
        />
        {busy || pending ? (
          <button type="button" onClick={cancel}>
            取消
          </button>
        ) : (
          <>
            <button
              type="button"
              className="spot-mic"
              title={
                voice?.asr === "Ready"
                  ? voice.remote
                    ? "按住说话，松开上传到远程服务"
                    : "按住说话"
                  : "语音未配置"
              }
              aria-label="按住说话"
              disabled={!!speaking}
              onPointerDown={(e) => {
                if (e.button === 0) {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  hold();
                }
              }}
              onLostPointerCapture={() => ptt.current?.release(false)}
              onKeyDown={(e) => {
                if ([" ", "Enter"].includes(e.key)) {
                  e.preventDefault();
                  if (!e.repeat) hold();
                }
              }}
              onKeyUp={(e) => {
                if ([" ", "Enter"].includes(e.key)) ptt.current?.release();
              }}
              onBlur={() => ptt.current?.release(false)}
            >
              <Icon name="mic" size={20} />
            </button>
            <button className="primary spot-send" type="submit" disabled={!input.trim() || locked}>
              发送
            </button>
          </>
        )}
      </form>
    </div>
  );
}
