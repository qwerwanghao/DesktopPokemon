import mark from "../../mark.svg";
import { petLabels, type PetId } from "../../engine3d/types";

export function PokeballBrandMark() {
  return <img src={mark} width="32" height="32" alt="" className="brand-mark" />;
}
export function PokeballNavIcon() {
  return (
    <svg
      className="nav-ball"
      aria-hidden="true"
      width="24"
      height="24"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
    >
      <circle cx="12" cy="12" r="9.5" />
      <path d="M2.5 12H9m6 0h6.5" />
      <circle cx="12" cy="12" r="3.1" />
    </svg>
  );
}
const paths = {
  bell: "M5 10a7 7 0 0 1 14 0q0 4 2 6v1H3v-1q2-2 2-6M10 20q2 3 4 0",
  waveform: "M3 11v2m4-6v10m5-14v18m5-14v10m4-7v4",
  book: "M12 6Q7 2 2 5v14q5-3 10 1 5-4 10-1V5q-5-3-10 1v14",
  gear: "M10 2h4l.6 2.5 2.2 1.3 2.5-.7 2 3.5-1.9 1.8v3.2l1.9 1.8-2 3.5-2.5-.7-2.2 1.3L14 22h-4l-.6-2.5-2.2-1.3-2.5.7-2-3.5 1.9-1.8v-3.2L2.7 8.6l2-3.5 2.5.7 2.2-1.3zM8.5 12a3.5 3.5 0 1 0 7 0 3.5 3.5 0 1 0-7 0",
  shield: "M12 2l9 4v5q-.5 7-9 11-8.5-4-9-11V6zM12 8v5m0 3v.1",
  mic: "M9 5a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0zM5 10v1a7 7 0 0 0 14 0v-1m-7 8v4",
  chat: "M6 18H4a2 2 0 0 1-2-2V6q0-2 2-2h16q2 0 2 2v10q0 2-2 2h-9l-5 4zM7 9h10M7 13h6",
  rotate: "M8 17c-10-1-8-9 4-9s14 8 4 9m-8 0-3-4m3 4-4 3",
  drop: "M12 2C10 6 5 10 5 14a7 7 0 0 0 14 0c0-4-5-8-7-12zM9 14q0 2 2 3",
  walk: "M15 4a1.6 1.6 0 1 1-3.2 0A1.6 1.6 0 0 1 15 4M5 13l2-4 5-2 4 5h4m-8-5-2 8 5 2 1 5m-6-7-1 3-5 3",
  eye: "M2 12q10-16 20 0-10 16-20 0zM9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0",
  next: "M9 6l6 6-6 6",
  down: "M6 9l6 6 6-6",
  bolt: "M14 2 4 14h7l-1 8 10-12h-7z",
  heart: "M12 21 3 12C-2 5 7 0 12 7c5-7 14-2 9 5z",
  stage: "M2 5q0-2 2-2h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2zM12 17v4m-5 0h10",
};
export function Icon({ name, size = 22 }: { name: keyof typeof paths; size?: number }) {
  return (
    <svg
      aria-hidden="true"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      stroke="currentColor"
      strokeWidth="1.8"
      fill="none"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d={paths[name]} />
    </svg>
  );
}

const crests = {
  pikachu: "M6 11Q1 6 2 2q5 1 8 7h4q3-6 8-7 1 4-4 9c5 8-1 11-6 11s-11-3-6-11",
  gengar:
    "M4.5 11.5Q3.5 7.5 4 4.2Q4.3 2.5 6 3.5Q8 4.6 9.3 6.6Q10 4.5 11 5.9Q12 3.3 13 5.9Q14 4.5 14.7 6.6Q16 4.6 18 3.5Q19.7 2.5 20 4.2Q20.5 7.5 19.5 11.5C21.3 16 19.2 21.5 12 21.5C4.8 21.5 2.7 16 4.5 11.5Z",
  maple: "M3 11C0 4 4 1 9 6l4-2-1 2h3c5-5 9-2 6 5 7 13-25 13-18 0",
};
export function PetCrestIcon({ pet }: { pet: PetId }) {
  return (
    <svg
      className="pet-crest"
      data-pet={pet}
      width="26"
      height="26"
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="currentColor"
    >
      <path d={crests[pet]} />
    </svg>
  );
}
export function PetAvatar({ pet, size = 36 }: { pet: PetId; size?: number }) {
  const maple = pet === "maple",
    ghost = pet === "gengar";
  return (
    <svg
      className="pet-avatar"
      data-pet={pet}
      width={size}
      height={size}
      role="img"
      aria-label={petLabels[pet]}
      viewBox="0 0 64 64"
    >
      <circle cx="32" cy="32" r="32" fill={ghost ? "#ede7ff" : maple ? "#ffe5ce" : "#fff2b8"} />
      {ghost ? (
        <g>
          <path
            fill="#7b5bc2"
            stroke="#452b75"
            strokeWidth="2"
            strokeLinejoin="round"
            d="M11.5 32.5Q8.5 22.8 8 15.8Q8 12.6 11.4 13.8Q16.2 15.4 20.6 19.2L22.5 15.2L25.8 18.2L28.5 13.6L30.8 17.2L32 12L33.2 17.2L35.5 13.6L38.2 18.2L41.5 15.2L43.4 19.2Q47.8 15.4 52.6 13.8Q56 12.6 56 15.8Q55.5 22.8 52.5 32.5C57.5 42.8 51.6 55.6 32 55.6C12.4 55.6 6.5 42.8 11.5 32.5Z"
          />
          <ellipse cx="32" cy="23.8" rx="11.2" ry="3.8" fill="#9a7dde" opacity="0.32" />
          <path
            fill="#ff4b66"
            stroke="#452b75"
            strokeWidth="1.2"
            strokeLinejoin="round"
            d="M14 29.4Q21 31.6 27.9 33.6C27.2 41.1 14.5 41 14 29.4Z"
          />
          <path
            fill="#ff4b66"
            stroke="#452b75"
            strokeWidth="1.2"
            strokeLinejoin="round"
            d="M50 29.4Q43 31.6 36.1 33.6C36.8 41.1 49.5 41 50 29.4Z"
          />
          <ellipse cx="22.4" cy="34.9" rx="2.4" ry="3.1" fill="#2a1645" />
          <ellipse cx="41.6" cy="34.9" rx="2.4" ry="3.1" fill="#2a1645" />
          <circle cx="21.1" cy="33.3" r="1.65" fill="white" />
          <circle cx="40.3" cy="33.3" r="1.65" fill="white" />
          <circle cx="23.5" cy="36.3" r="0.72" fill="white" />
          <circle cx="42.7" cy="36.3" r="0.72" fill="white" />
          <ellipse cx="14" cy="40.8" rx="3.4" ry="1.8" fill="#f992bc" opacity="0.54" />
          <ellipse cx="50" cy="40.8" rx="3.4" ry="1.8" fill="#f992bc" opacity="0.54" />
          <path
            fill="white"
            stroke="#452b75"
            strokeWidth="1.3"
            strokeLinejoin="round"
            d="M17 41.2Q32 45.2 47 41.2C44.5 52.8 19.5 52.8 17 41.2Z"
          />
          <path
            stroke="#5f4592"
            strokeWidth="1.15"
            strokeLinecap="round"
            d="M22.8 42.7v4.6M28.8 43.4v6.1M35.2 43.4v6.1M41.2 42.7v4.6"
          />
          <g>
            <ellipse
              cx="13.5"
              cy="49.2"
              rx="4.4"
              ry="3.8"
              transform="rotate(-24 13.5 49.2)"
              fill="#7b5bc2"
              stroke="#452b75"
              strokeWidth="1.75"
            />
            <path
              stroke="#452b75"
              strokeWidth="1.1"
              strokeLinecap="round"
              d="M11.6 47.4l1.1 1.6M13.9 46.7l0.6 1.7"
            />
          </g>
          <g>
            <ellipse
              cx="50.5"
              cy="49.2"
              rx="4.4"
              ry="3.8"
              transform="rotate(24 50.5 49.2)"
              fill="#7b5bc2"
              stroke="#452b75"
              strokeWidth="1.75"
            />
            <path
              stroke="#452b75"
              strokeWidth="1.1"
              strokeLinecap="round"
              d="M52.4 47.4l-1.1 1.6M50.1 46.7l-0.6 1.7"
            />
          </g>
        </g>
      ) : (
        <g>
          <path
            fill={maple ? "#f87730" : "#ffce23"}
            d={
              maple
                ? "M10 30C2 10 13 4 25 17l12-4-2 3 5 1C52 4 62 11 54 30 76 65-12 65 10 30"
                : "M13 30Q2 17 8 6q10 4 16 15h16Q46 10 56 6q6 11-5 24C66 66-2 66 13 30"
            }
          />
          {maple ? (
            <>
              <path fill="#fff2da" d="M7 37q14-2 25-7 11 5 25 7 1 14-25 16Q6 51 7 37" />
              <path fill="#492c32" d="M12 25Q6 4 23 19zm40 0q6-21-11-6z" />
            </>
          ) : (
            <path fill="#302327" d="M7 18Q6 9 8 6l10 7-11 5m50 0q1-9-1-12l-10 7z" />
          )}
          {[0, 1].map((i) => (
            <g key={i} transform={i ? "translate(64) scale(-1 1)" : undefined}>
              {maple && (
                <>
                  <path fill="#b84028" d="M11 34q4-11 15-4l2 10-8 3z" />
                  <ellipse cx="22" cy="24" rx="4" ry="2" fill="#fff2da" />
                </>
              )}
              <circle cx="21" cy="34" r="4.3" fill="#372225" />
              <circle cx="22" cy="32" r="1.6" fill="white" />
              <ellipse cx="15.5" cy="42" rx="5" ry={maple ? 2 : 4.7} fill={maple ? "#ffa18d" : "#ed4931"} />
            </g>
          ))}
          <path fill="#432429" d="M29 37h6l-3 3zM26 41q4 2 6-1 2 3 6 1-6 18-12 0" />
          <path fill="#fa8d87" d="M29 46q3-3 6 0-3 6-6 0" />
        </g>
      )}
    </svg>
  );
}
