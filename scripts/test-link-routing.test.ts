import { describe, expect, it } from "bun:test";
import {
  isHttpUrl,
  isLocalNetworkUrl,
  resolveLinkTarget,
  shouldInvertLinkTarget,
} from "../src/lib/linkRouting";

describe("isHttpUrl", () => {
  it("accepts http and https URLs and rejects others", () => {
    expect(isHttpUrl("https://github.com/owner/repo")).toBe(true);
    expect(isHttpUrl("http://localhost:3000/test")).toBe(true);
    expect(isHttpUrl("  https://example.com  ")).toBe(true);
    expect(isHttpUrl("#section")).toBe(false);
    expect(isHttpUrl("/relative/path")).toBe(false);
    expect(isHttpUrl("mailto:user@example.com")).toBe(false);
    expect(isHttpUrl("javascript:void(0)")).toBe(false);
    expect(isHttpUrl("")).toBe(false);
    expect(isHttpUrl("not a url")).toBe(false);
  });
});

describe("isLocalNetworkUrl", () => {
  it("detects localhost, loopback, .local, and private IP ranges", () => {
    expect(isLocalNetworkUrl("http://localhost")).toBe(true);
    expect(isLocalNetworkUrl("http://localhost:3000/api")).toBe(true);
    expect(isLocalNetworkUrl("http://app.localhost:8080")).toBe(true);
    expect(isLocalNetworkUrl("http://127.0.0.1:43110")).toBe(true);
    expect(isLocalNetworkUrl("http://127.255.0.1")).toBe(true);
    expect(isLocalNetworkUrl("http://[::1]:5173")).toBe(true);
    expect(isLocalNetworkUrl("https://[::1]/")).toBe(true);
    expect(isLocalNetworkUrl("http://devbox.local:8000")).toBe(true);
    expect(isLocalNetworkUrl("http://10.0.0.1")).toBe(true);
    expect(isLocalNetworkUrl("http://10.255.255.1:9000")).toBe(true);
    expect(isLocalNetworkUrl("http://172.16.0.1")).toBe(true);
    expect(isLocalNetworkUrl("http://172.31.255.254:3000")).toBe(true);
    expect(isLocalNetworkUrl("http://192.168.1.42:8080")).toBe(true);
  });

  it("returns false for public domains, non-private IPs, and invalid URLs", () => {
    expect(isLocalNetworkUrl("https://github.com/ischca/chiasma")).toBe(false);
    expect(isLocalNetworkUrl("https://example.com")).toBe(false);
    expect(isLocalNetworkUrl("http://172.15.255.255")).toBe(false);
    expect(isLocalNetworkUrl("http://172.32.0.1")).toBe(false);
    expect(isLocalNetworkUrl("http://192.169.1.1")).toBe(false);
    expect(isLocalNetworkUrl("http://8.8.8.8")).toBe(false);
    expect(isLocalNetworkUrl("http://999.999.999.999")).toBe(false);
    expect(isLocalNetworkUrl("")).toBe(false);
    expect(isLocalNetworkUrl("not-a-url")).toBe(false);
    expect(isLocalNetworkUrl("#hash")).toBe(false);
    expect(isLocalNetworkUrl("/relative")).toBe(false);
  });
});

describe("resolveLinkTarget", () => {
  const webUrl = "https://github.com/ischca/chiasma";
  const localUrl = "http://localhost:3000";

  it("routes web URLs according to webPref and invert", () => {
    expect(
      resolveLinkTarget(webUrl, { webPref: "in_app", localPref: "external" })
    ).toBe("in_app");
    expect(
      resolveLinkTarget(webUrl, { webPref: "in_app", localPref: "external" }, { invert: true })
    ).toBe("external");
    expect(
      resolveLinkTarget(webUrl, { webPref: "external", localPref: "in_app" })
    ).toBe("external");
    expect(
      resolveLinkTarget(webUrl, { webPref: "external", localPref: "in_app" }, { invert: true })
    ).toBe("in_app");
  });

  it("routes local URLs according to localPref and invert", () => {
    expect(
      resolveLinkTarget(localUrl, { webPref: "external", localPref: "in_app" })
    ).toBe("in_app");
    expect(
      resolveLinkTarget(localUrl, { webPref: "external", localPref: "in_app" }, { invert: true })
    ).toBe("external");
    expect(
      resolveLinkTarget(localUrl, { webPref: "in_app", localPref: "external" })
    ).toBe("external");
    expect(
      resolveLinkTarget(localUrl, { webPref: "in_app", localPref: "external" }, { invert: true })
    ).toBe("in_app");
  });
});

describe("shouldInvertLinkTarget", () => {
  it("returns true for Cmd-click, Ctrl-click, and middle-click", () => {
    expect(shouldInvertLinkTarget({ metaKey: false, ctrlKey: false, button: 0 })).toBe(false);
    expect(shouldInvertLinkTarget({ metaKey: true, ctrlKey: false, button: 0 })).toBe(true);
    expect(shouldInvertLinkTarget({ metaKey: false, ctrlKey: true, button: 0 })).toBe(true);
    expect(shouldInvertLinkTarget({ metaKey: false, ctrlKey: false, button: 1 })).toBe(true);
    expect(shouldInvertLinkTarget({ metaKey: false, ctrlKey: false, button: 2 })).toBe(false);
  });
});
