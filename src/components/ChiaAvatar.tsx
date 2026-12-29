import React from "react";
import {
  DEFAULT_CHIA_APPEARANCE,
  type ChiaAccessory,
  type ChiaActivityPhase,
  type ChiaAppearanceConfig,
  type ChiaBaseShape,
  type ChiaBgColor,
  type ChiaBotRole,
  type ChiaLifecycleState,
  type ChiaOutfit,
} from "../lib/chia";

export type ChiaMood =
  | "idle"
  | "thinking"
  | "working"
  | "success"
  | "waiting_human"
  | "paused"
  | "disconnected";

const BG_COLORS: Record<ChiaBgColor, { fill: string; ring: string }> = {
  indigo: { fill: "#6366f1", ring: "#a5b4fc" },
  mint: { fill: "#10b981", ring: "#6ee7b7" },
  peach: { fill: "#f97316", ring: "#fdba74" },
  sky: { fill: "#0ea5e9", ring: "#7dd3fc" },
  lavender: { fill: "#a855f7", ring: "#d8b4fe" },
  amber: { fill: "#eab308", ring: "#fde047" },
};

const ROLE_APPEARANCES: Record<ChiaBotRole, ChiaAppearanceConfig> = {
  researcher: {
    baseShape: "cloud",
    bgColor: "sky",
    outfit: "scarf",
    accessory: "magnifier",
  },
  developer: {
    baseShape: "prism",
    bgColor: "indigo",
    outfit: "hoodie",
    accessory: "wrench",
  },
  qa: {
    baseShape: "star",
    bgColor: "mint",
    outfit: "vest",
    accessory: "glasses",
  },
  coordinator: {
    baseShape: "sprout",
    bgColor: "peach",
    outfit: "cape",
    accessory: "clipboard",
  },
};

export function deriveBotAvatarConfig(role: ChiaBotRole): ChiaAppearanceConfig {
  return ROLE_APPEARANCES[role];
}

export function chiaLifecycleToMood(state: ChiaLifecycleState | undefined): ChiaMood {
  switch (state) {
    case "paused":
    case "disabled":
      return "paused";
    case "acting":
      return "working";
    case "waiting_human":
      return "waiting_human";
    case "monitoring":
      return "thinking";
    case "idle":
    case undefined:
      return "idle";
  }
}

const ACTIVITY_PHASE_MOODS: Record<ChiaActivityPhase, ChiaMood> = {
  paused: "paused",
  disabled: "paused",
  disconnected: "disconnected",
  judging: "thinking",
  delegating: "thinking",
  executing: "working",
  waiting_human: "waiting_human",
  completed: "success",
  monitoring: "idle",
};

const FAILURE_OUTCOMES = new Set(["failed", "partial_failure", "interrupted"]);

export function chiaActivityPhaseToMood(
  phase: ChiaActivityPhase | undefined,
  latestOutcome?: string
): ChiaMood {
  if (!phase) return "idle";
  if (phase === "completed" && latestOutcome && FAILURE_OUTCOMES.has(latestOutcome)) {
    return "waiting_human";
  }
  return ACTIVITY_PHASE_MOODS[phase];
}

export function botTaskStatusToMood(status: string): ChiaMood {
  switch (status) {
    case "running":
      return "working";
    case "queued":
      return "thinking";
    case "completed":
      return "success";
    case "awaiting_approval":
    case "approval_wait":
      return "waiting_human";
    default:
      return "paused";
  }
}

export function toBotRoleSafe(role: string): ChiaBotRole {
  if (role === "developer" || role === "qa" || role === "coordinator") {
    return role;
  }
  return "researcher";
}

function BaseLayer({ shape }: { shape: ChiaBaseShape }) {
  return (
    <g>
      {shape === "prism" && (
        <>
          <polygon points="18,22 25,10 31,20" fill="#f8fafc" stroke="#1e293b" strokeWidth="1.6" />
          <polygon points="46,22 39,10 33,20" fill="#f8fafc" stroke="#1e293b" strokeWidth="1.6" />
        </>
      )}
      {shape === "sprout" && (
        <path
          d="M32 18 C32 10, 24 9, 24 14 C24 17, 29 18, 32 18 Z M32 18 C32 10, 40 9, 40 14 C40 17, 35 18, 32 18 Z"
          fill="#86efac"
          stroke="#1e293b"
          strokeWidth="1.4"
        />
      )}
      {shape === "cloud" && (
        <>
          <circle cx="20" cy="21" r="6" fill="#f8fafc" stroke="#1e293b" strokeWidth="1.5" />
          <circle cx="44" cy="21" r="6" fill="#f8fafc" stroke="#1e293b" strokeWidth="1.5" />
        </>
      )}
      {shape === "star" && (
        <>
          <polygon points="15,18 22,12 26,22" fill="#fef08a" stroke="#1e293b" strokeWidth="1.5" />
          <polygon points="49,18 42,12 38,22" fill="#fef08a" stroke="#1e293b" strokeWidth="1.5" />
        </>
      )}
      <rect
        x="16"
        y="17"
        width="32"
        height="29"
        rx="14"
        fill="#f8fafc"
        stroke="#1e293b"
        strokeWidth="1.8"
      />
    </g>
  );
}

function OutfitLayer({ outfit }: { outfit: ChiaOutfit }) {
  switch (outfit) {
    case "hoodie":
      return (
        <path
          d="M17 44 C17 38, 47 38, 47 44 L49 54 L15 54 Z"
          fill="#334155"
          stroke="#0f172a"
          strokeWidth="1.5"
        />
      );
    case "cape":
      return (
        <path
          d="M18 43 L12 55 L52 55 L46 43 Z"
          fill="#7c3aed"
          stroke="#1e293b"
          strokeWidth="1.5"
        />
      );
    case "vest":
      return (
        <path
          d="M19 43 L45 43 L47 54 L17 54 Z"
          fill="#0f766e"
          stroke="#1e293b"
          strokeWidth="1.5"
        />
      );
    case "scarf":
      return (
        <g>
          <rect x="20" y="42" width="24" height="6" rx="3" fill="#f43f5e" stroke="#1e293b" strokeWidth="1.4" />
          <rect x="35" y="46" width="6" height="8" rx="2" fill="#e11d48" stroke="#1e293b" strokeWidth="1.4" />
        </g>
      );
    case "collar":
      return (
        <g>
          <path d="M22 44 L32 49 L42 44 L39 51 L25 51 Z" fill="#38bdf8" stroke="#1e293b" strokeWidth="1.4" />
          <circle cx="32" cy="47" r="2.2" fill="#fbbf24" stroke="#1e293b" strokeWidth="1.1" />
        </g>
      );
  }
}

function ActiveEyesExpression({ thinking }: { thinking: boolean }) {
  const lx = thinking ? 27 : 26;
  const rx = thinking ? 39 : 38;
  const cy = thinking ? 29 : 30;
  return (
    <>
      <g className="chia-avatar-eyes">
        <circle cx={lx} cy={cy} r="2.3" fill="#1e293b" />
        <circle cx={rx} cy={cy} r="2.3" fill="#1e293b" />
        <circle cx={lx + 0.7} cy={cy - 0.8} r="0.8" fill="#ffffff" />
        <circle cx={rx + 0.7} cy={cy - 0.8} r="0.8" fill="#ffffff" />
      </g>
      <path
        d={thinking ? "M28 35 Q32 34 36 36" : "M28 35 Q32 38 36 35"}
        fill="none"
        stroke="#1e293b"
        strokeWidth="1.8"
        strokeLinecap="round"
      />
    </>
  );
}

function ExpressionLayer({ mood }: { mood: ChiaMood }) {
  return (
    <g>
      <circle cx="23" cy="34" r="2.4" fill="#fda4af" opacity="0.7" />
      <circle cx="41" cy="34" r="2.4" fill="#fda4af" opacity="0.7" />
      {mood === "paused" && (
        <>
          <path d="M23 30 Q26 32 29 30" fill="none" stroke="#1e293b" strokeWidth="1.8" strokeLinecap="round" />
          <path d="M35 30 Q38 32 41 30" fill="none" stroke="#1e293b" strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="32" cy="35" r="1.4" fill="#64748b" />
        </>
      )}
      {mood === "success" && (
        <>
          <path d="M23 31 Q26 27 29 31" fill="none" stroke="#1e293b" strokeWidth="2" strokeLinecap="round" />
          <path d="M35 31 Q38 27 41 31" fill="none" stroke="#1e293b" strokeWidth="2" strokeLinecap="round" />
          <path d="M28 35 Q32 39 36 35" fill="none" stroke="#1e293b" strokeWidth="1.8" strokeLinecap="round" />
        </>
      )}
      {mood === "disconnected" && (
        <>
          <line x1="23.5" y1="28.5" x2="28.5" y2="32.5" stroke="#64748b" strokeWidth="1.8" strokeLinecap="round" />
          <line x1="28.5" y1="28.5" x2="23.5" y2="32.5" stroke="#64748b" strokeWidth="1.8" strokeLinecap="round" />
          <line x1="35.5" y1="28.5" x2="40.5" y2="32.5" stroke="#64748b" strokeWidth="1.8" strokeLinecap="round" />
          <line x1="40.5" y1="28.5" x2="35.5" y2="32.5" stroke="#64748b" strokeWidth="1.8" strokeLinecap="round" />
          <line x1="28" y1="36" x2="36" y2="36" stroke="#64748b" strokeWidth="1.6" strokeLinecap="round" />
        </>
      )}
      {mood === "waiting_human" && (
        <>
          <g className="chia-avatar-eyes">
            <circle cx="26" cy="30" r="2.4" fill="#1e293b" />
            <circle cx="38" cy="30" r="2.4" fill="#1e293b" />
          </g>
          <circle cx="32" cy="36" r="2" fill="none" stroke="#1e293b" strokeWidth="1.6" />
          <circle cx="51" cy="14" r="5" fill="#fbbf24" stroke="#1e293b" strokeWidth="1.2" />
        </>
      )}
      {(mood === "idle" || mood === "thinking" || mood === "working") && (
        <ActiveEyesExpression thinking={mood === "thinking"} />
      )}
    </g>
  );
}

function AccessoryLayer({ accessory }: { accessory: ChiaAccessory }) {
  switch (accessory) {
    case "antenna":
      return (
        <g>
          <line x1="32" y1="17" x2="32" y2="9" stroke="#1e293b" strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="32" cy="8" r="3" fill="#38bdf8" stroke="#1e293b" strokeWidth="1.4" />
        </g>
      );
    case "glasses":
      return (
        <g fill="none" stroke="#0f172a" strokeWidth="1.6">
          <rect x="21" y="26.5" width="9" height="6.5" rx="2" />
          <rect x="34" y="26.5" width="9" height="6.5" rx="2" />
          <line x1="30" y1="29.5" x2="34" y2="29.5" />
        </g>
      );
    case "headphones":
      return (
        <g>
          <path d="M15 31 C15 16, 49 16, 49 31" fill="none" stroke="#334155" strokeWidth="2.6" />
          <rect x="12" y="26" width="5" height="10" rx="2" fill="#38bdf8" stroke="#1e293b" strokeWidth="1.2" />
          <rect x="47" y="26" width="5" height="10" rx="2" fill="#38bdf8" stroke="#1e293b" strokeWidth="1.2" />
        </g>
      );
    case "beret":
      return (
        <ellipse cx="32" cy="16" rx="13" ry="5" fill="#fb7185" stroke="#1e293b" strokeWidth="1.5" />
      );
    case "magnifier":
      return (
        <g>
          <circle cx="48" cy="42" r="5" fill="#bae6fd" stroke="#1e293b" strokeWidth="1.5" />
          <line x1="51.5" y1="45.5" x2="55" y2="49" stroke="#1e293b" strokeWidth="2" strokeLinecap="round" />
        </g>
      );
    case "wrench":
      return (
        <path
          d="M46 40 L53 47 M44 38 A3 3 0 0 1 48 42"
          fill="none"
          stroke="#cbd5e1"
          strokeWidth="2.4"
          strokeLinecap="round"
        />
      );
    case "clipboard":
      return (
        <rect x="44" y="38" width="9" height="12" rx="1.5" fill="#fde68a" stroke="#1e293b" strokeWidth="1.4" />
      );
    case "crown":
      return (
        <polygon
          points="23,17 26,9 32,14 38,9 41,17"
          fill="#fbbf24"
          stroke="#1e293b"
          strokeWidth="1.4"
        />
      );
    case "none":
      return null;
  }
}

export interface ChiaAvatarProps {
  config?: ChiaAppearanceConfig | undefined;
  mood?: ChiaMood | undefined;
  size?: number | undefined;
  testId?: string | undefined;
}

export const ChiaAvatar = React.memo<ChiaAvatarProps>((props) => {
  const config = props.config ?? DEFAULT_CHIA_APPEARANCE;
  const mood = props.mood ?? "idle";
  const size = props.size ?? 36;
  const palette = BG_COLORS[config.bgColor];

  return (
    <span
      className={`chia-avatar chia-avatar--${mood}`}
      data-testid={props.testId ?? "chia-avatar"}
      data-mood={mood}
      style={{ width: size, height: size }}
      aria-hidden="true"
    >
      <svg viewBox="0 0 64 64" width={size} height={size}>
        <circle
          cx="32"
          cy="32"
          r="29"
          fill={palette.fill}
          fillOpacity="0.22"
          stroke={palette.ring}
          strokeWidth="2"
        />
        <OutfitLayer outfit={config.outfit} />
        <BaseLayer shape={config.baseShape} />
        <ExpressionLayer mood={mood} />
        <AccessoryLayer accessory={config.accessory} />
      </svg>
    </span>
  );
});
