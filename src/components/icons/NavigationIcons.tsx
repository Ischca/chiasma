import React from "react";

export const IconChiasma: React.FC = () => (
  <svg width="16" height="16" viewBox="0 0 20 20" fill="none">
    <defs>
      <linearGradient id="chiasmaHelixCyan" x1="15" y1="4" x2="5" y2="16" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#67e8f9" />
        <stop offset="55%" stopColor="#38bdf8" />
        <stop offset="100%" stopColor="#818cf8" />
      </linearGradient>
      <linearGradient id="chiasmaHelixCoral" x1="15" y1="5" x2="5" y2="15" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stopColor="#fb7185" />
        <stop offset="50%" stopColor="#c084fc" />
        <stop offset="100%" stopColor="#818cf8" />
      </linearGradient>
    </defs>
    <path
      d="M14.8 6.8C13.8 4.2 10.6 2.8 8.0 4.3C5.8 5.6 5.6 8.6 4.1 10.6C2.8 12.4 4.2 15.2 6.8 15.6C9.6 16.0 11.4 17.2 13.8 15.8C15.1 15.0 15.4 13.4 14.4 12.6"
      stroke="url(#chiasmaHelixCoral)"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
    <path
      d="M14.5 5.4C12.2 4.2 9.8 5.6 7.2 5.2C4.5 4.8 3.2 7.6 4.3 10.2C5.3 12.6 5.6 15.8 8.2 16.6C10.8 17.4 12.6 14.2 14.6 13.2"
      stroke="url(#chiasmaHelixCyan)"
      strokeWidth="1.85"
      strokeLinecap="round"
      strokeLinejoin="round"
    />
  </svg>
);

export const IconFile: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <path d="M9.5 2H4.5C3.95 2 3.5 2.45 3.5 3V13C3.5 13.55 3.95 14 4.5 14H11.5C12.05 14 12.5 13.55 12.5 13V5L9.5 2Z" />
    <path d="M9.5 2V5H12.5" />
  </svg>
);

export const IconTerminal: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <rect x="2" y="3" width="12" height="10" rx="1.8" />
    <path d="M5 6.5L7 8L5 9.5" />
    <path d="M8 9.5H10.5" />
  </svg>
);

export const IconCopy: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
    <path d="M10.5 5.5V3.5C10.5 2.95 10.05 2.5 9.5 2.5H3.5C2.95 2.5 2.5 2.95 2.5 3.5V9.5C2.5 10.05 2.95 10.5 3.5 10.5H5.5" />
  </svg>
);

export const IconSpeaker: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <path d="M3 6.5H5.5L9 3.5V12.5L5.5 9.5H3V6.5Z" />
    <path d="M11.2 5.8C12 6.6 12 9.4 11.2 10.2" />
  </svg>
);

export const IconThumbUp: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <path d="M5.5 7.5L7.5 3C8.1 3 8.8 3.5 8.8 4.3V6.5H12.2C12.8 6.5 13.2 7.1 13.1 7.7L12.3 12.2C12.2 12.7 11.7 13 11.2 13H5.5V7.5Z" />
    <path d="M3 7.5H5.5V13H3V7.5Z" />
  </svg>
);

export const IconThumbDown: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <path d="M5.5 8.5L7.5 13C8.1 13 8.8 12.5 8.8 11.7V9.5H12.2C12.8 9.5 13.2 8.9 13.1 8.3L12.3 3.8C12.2 3.3 11.7 3 11.2 3H5.5V8.5Z" />
    <path d="M3 3H5.5V8.5H3V3Z" />
  </svg>
);

export const IconFolder: React.FC = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <path d="M2 4.5C2 3.95 2.45 3.5 3 3.5H6.2L7.7 5H13C13.55 5 14 5.45 14 6V12C14 12.55 13.55 13 13 13H3C2.45 13 2 12.55 2 12V4.5Z" />
  </svg>
);

export const IconProjectRepo: React.FC = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M1.8 4.2C1.8 3.65 2.25 3.2 2.8 3.2H6.1L7.5 4.7H13.2C13.75 4.7 14.2 5.15 14.2 5.7V12.2C14.2 12.75 13.75 13.2 13.2 13.2H2.8C2.25 13.2 1.8 12.75 1.8 12.2V4.2Z" />
    <circle cx="6.2" cy="7.6" r="0.95" />
    <circle cx="9.9" cy="9.9" r="0.95" />
    <path d="M6.2 8.55V11.1" />
    <path d="M6.2 9.9H8.95" />
  </svg>
);

export const IconEpic: React.FC = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.45" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8 2L14 5.2L8 8.4L2 5.2L8 2Z" />
    <path d="M2 8.3L8 11.5L14 8.3" />
    <path d="M2 11.3L8 14.5L14 11.3" />
  </svg>
);

export const IconSubTree: React.FC = () => (
  <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="5" cy="3.5" r="1.7" />
    <circle cx="5" cy="12.5" r="1.7" />
    <circle cx="11.5" cy="12.5" r="1.7" />
    <path d="M5 5.3V10.7" />
    <path d="M5 7.5C5 9 11.5 7.5 11.5 10.7" />
  </svg>
);

export const IconCodeSession: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d="M5.2 4.8L2.2 8L5.2 11.2" />
    <path d="M10.8 4.8L13.8 8L10.8 11.2" />
    <path d="M9.2 3.5L6.8 12.5" />
  </svg>
);

export const IconSliders: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
    <path d="M5 2.5V6.5" />
    <path d="M5 10.5V13.5" />
    <circle cx="5" cy="8.5" r="1.7" />
    <path d="M11 2.5V5.5" />
    <path d="M11 9.5V13.5" />
    <circle cx="11" cy="7.5" r="1.7" />
  </svg>
);

export const IconEdit: React.FC = () => (
  <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d="M11.2 2.5L13.5 4.8L5.5 12.8H3.2V10.5L11.2 2.5Z" />
  </svg>
);

export const IconBranch: React.FC = () => (
  <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <circle cx="4.5" cy="4.5" r="1.8" />
    <circle cx="4.5" cy="11.5" r="1.8" />
    <circle cx="11.5" cy="6.5" r="1.8" />
    <path d="M4.5 6.3V9.7" />
    <path d="M9.7 6.5H6.5C5.4 6.5 4.5 7.4 4.5 8.5" />
  </svg>
);

export const IconBoard: React.FC = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <rect x="2" y="2.5" width="3.3" height="11" rx="0.8" />
    <rect x="6.35" y="2.5" width="3.3" height="7.5" rx="0.8" />
    <rect x="10.7" y="2.5" width="3.3" height="9.5" rx="0.8" />
  </svg>
);

export const IconCloudTerminal: React.FC = () => (
  <svg width="42" height="42" viewBox="0 0 36 36" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
    <path d="M10.5 27.5H25.2C28.95 27.5 32 24.45 32 20.7C32 17.25 29.45 14.4 26.1 13.95C25.1 9.65 21.25 6.5 16.65 6.5C11.3 6.5 7 10.8 7 16.15C7 16.55 7.03 16.95 7.08 17.34C4.74 18.2 3.1 20.44 3.1 23.08C3.1 25.52 5.08 27.5 7.52 27.5H10.5Z" />
    <path d="M13.5 17.5L16.3 20.1L13.5 22.7" />
    <path d="M18.2 22.7H22.2" />
  </svg>
);

export const IconLaptop: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <rect x="2.5" y="3.5" width="11" height="7.5" rx="1.2" />
    <path d="M1.5 12.5H14.5" />
  </svg>
);

export const IconSettings: React.FC = () => (
  <svg width="13.5" height="13.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="8" cy="8" r="2.2" />
    <path d="M8 2.2V3.6M8 12.4V13.8M2.2 8H3.6M12.4 8H13.8M3.9 3.9L4.9 4.9M11.1 11.1L12.1 12.1M12.1 3.9L11.1 4.9M4.9 11.1L3.9 12.1" />
  </svg>
);

export const IconSearch: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
    <circle cx="7.2" cy="7.2" r="4.3" />
    <path d="M10.5 10.5L13.5 13.5" />
  </svg>
);

export const IconSidebarLeft: React.FC = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <rect x="2" y="2.5" width="12" height="11" rx="1.8" />
    <path d="M6 2.5V13.5" />
  </svg>
);

export const IconSidebarRight: React.FC = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4">
    <rect x="2" y="2.5" width="12" height="11" rx="1.8" />
    <path d="M10 2.5V13.5" />
  </svg>
);

export const IconSync: React.FC = () => (
  <svg width="13.5" height="13.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d="M13.2 5.8A5.4 5.4 0 0 0 3.4 4.8L2.5 6.2" />
    <path d="M2.5 3.3V6.2H5.4" />
    <path d="M2.8 10.2A5.4 5.4 0 0 0 12.6 11.2L13.5 9.8" />
    <path d="M13.5 12.7V9.8H10.6" />
  </svg>
);

export const IconDiff: React.FC = () => (
  <svg width="13.5" height="13.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
    <path d="M8 3.2V9.2" />
    <path d="M5 6.2H11" />
    <path d="M5 12.2H11" />
  </svg>
);

export const IconExternalIde: React.FC = () => (
  <svg width="13.5" height="13.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d="M9.5 2.5H13.5V6.5" />
    <path d="M13.5 2.5L7.5 8.5" />
    <path d="M7 3.5H4C3.17 3.5 2.5 4.17 2.5 5V12C2.5 12.83 3.17 13.5 4 13.5H11C11.83 13.5 12.5 12.83 12.5 12V9" />
  </svg>
);

export const IconApproval: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <circle cx="8" cy="8" r="5.5" />
    <path d="M5.7 8.1L7.3 9.7L10.5 6.5" />
  </svg>
);

export const IconChevronDown: React.FC = () => (
  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3 4.5L6 7.5L9 4.5" />
  </svg>
);

export const IconChevronUp: React.FC = () => (
  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3 7.5L6 4.5L9 7.5" />
  </svg>
);

export const IconChevronLeft: React.FC = () => (
  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M7.5 3L4.5 6L7.5 9" />
  </svg>
);

export const IconChevronRight: React.FC = () => (
  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M4.5 3L7.5 6L4.5 9" />
  </svg>
);

export const IconMoreHorizontal: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <circle cx="3.5" cy="8" r="0.9" fill="currentColor" />
    <circle cx="8" cy="8" r="0.9" fill="currentColor" />
    <circle cx="12.5" cy="8" r="0.9" fill="currentColor" />
  </svg>
);

export const IconArchive: React.FC = () => (
  <svg width="12.5" height="12.5" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <rect x="2" y="3" width="12" height="3" rx="0.8" />
    <path d="M3.2 6V12.2C3.2 12.75 3.65 13.2 4.2 13.2H11.8C12.35 13.2 12.8 12.75 12.8 12.2V6" />
    <path d="M6.5 9H9.5" />
  </svg>
);

export const IconBolt: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <path d="M8.8 2L3.5 9H8L7.2 14L12.5 7H8L8.8 2Z" />
  </svg>
);

export const IconStop: React.FC = () => (
  <svg width="11" height="11" viewBox="0 0 14 14" fill="currentColor">
    <rect x="3" y="3" width="8" height="8" rx="1.6" />
  </svg>
);

/** 一時停止の状態表示。輪の中に2本線を引く。 */
export const IconPause: React.FC = () => (
  <svg width="9" height="9" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
    <circle cx="5" cy="5" r="4.1" />
    <path d="M4 3.4V6.6" />
    <path d="M6 3.4V6.6" />
  </svg>
);

export const IconCommit: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
    <circle cx="8" cy="8" r="2.6" />
    <path d="M1.8 8H5.4" />
    <path d="M10.6 8H14.2" />
  </svg>
);

export const IconMerge: React.FC = () => (
  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
    <circle cx="4.5" cy="4" r="1.7" />
    <circle cx="4.5" cy="12" r="1.7" />
    <circle cx="11.5" cy="8" r="1.7" />
    <path d="M4.5 5.7V10.3" />
    <path d="M4.5 5.7C4.5 8 7.5 8 9.8 8" />
  </svg>
);
