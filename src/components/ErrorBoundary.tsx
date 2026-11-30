import React from "react";
import { IconAlertTriangle, IconRefresh } from "./Icons";

interface Props {
  children: React.ReactNode;
}

interface State {
  hasError: boolean;
  errorMessage: string;
}

export class ErrorBoundary extends React.Component<Props, State> {
  constructor(props: Props) {
    super(props);
    this.state = { hasError: false, errorMessage: "" };
  }

  static getDerivedStateFromError(error: Error): State {
    return {
      hasError: true,
      errorMessage: error.message || "予期しないレンダリングエラーが発生しました",
    };
  }

  override componentDidCatch(error: Error, info: React.ErrorInfo): void {
    console.error("[Chiasma ErrorBoundary]", error, info);
  }

  override render(): React.ReactNode {
    if (this.state.hasError) {
      return (
        <div
          style={{
            minHeight: "100vh",
            background: "#16161a",
            color: "#f4f4f6",
            display: "flex",
            flexDirection: "column",
            alignItems: "center",
            justifyContent: "center",
            padding: "24px",
            gap: "12px",
            fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', sans-serif",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: "8px", color: "#f87171" }}>
            <IconAlertTriangle />
            <strong style={{ fontSize: "15px" }}>Chiasma UI でエラーが発生しました</strong>
          </div>
          <p
            style={{
              margin: 0,
              maxWidth: "520px",
              fontSize: "12.5px",
              color: "#a1a1aa",
              textAlign: "center",
              wordBreak: "break-word",
            }}
          >
            {this.state.errorMessage}
          </p>
          <div style={{ display: "flex", gap: "8px", marginTop: "6px" }}>
            <button
              type="button"
              onClick={() => this.setState({ hasError: false, errorMessage: "" })}
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: "6px",
                padding: "7px 14px",
                borderRadius: "8px",
                background: "rgba(255,255,255,0.08)",
                border: "1px solid rgba(255,255,255,0.12)",
                color: "#f4f4f6",
                fontSize: "12.5px",
                cursor: "pointer",
                outline: "none",
              }}
            >
              <IconRefresh /> 再試行
            </button>
            <button
              type="button"
              onClick={() => window.location.reload()}
              style={{
                padding: "7px 14px",
                borderRadius: "8px",
                background: "#2563eb",
                border: "none",
                color: "#ffffff",
                fontSize: "12.5px",
                cursor: "pointer",
                outline: "none",
              }}
            >
              アプリを再読み込み
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}
