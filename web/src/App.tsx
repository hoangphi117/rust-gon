import { FormEvent, useEffect, useRef, useState } from "react";
import brandIcon from "./assets/icons/favicon-192x192.png";
import {
  ApiClientError,
  createShortUrl,
  deleteShortUrl,
  getCurrentUser,
  getQrCodeUrl,
  getShortUrlStats,
  listUserUrls,
  logoutUser,
  type QrCorners,
  type QrFrame,
  type QrPattern,
  type QrStyleOptions,
  type UrlItem,
  type UrlStatsResponse,
  type UserResponse,
} from "./api/client";
import { AuthModal } from "./components/AuthModal";
import { ProfileView } from "./components/ProfileView";
import { QrPreviewGraphic } from "./components/QrPreviewGraphic";
import { extractShortCode, toUtcRfc3339 } from "./lib/format";
import {
  getErrorField,
  toUserErrorMessage,
  type FormField,
} from "./lib/errors";
import { saveLedgerEntry } from "./lib/ledger";

type CreateMode = "link" | "qr";
type LinkSubmitAction = "link" | "link_and_qr";
type PageView = "home" | "profile";

interface ErrorNotice {
  isRateLimit: boolean;
  message: string;
}

interface ShortLinkResultItem {
  shortCode: string;
  shortUrl: string;
  longUrl: string;
  includeQr: boolean;
}

interface QrResult {
  shortCode: string;
  destinationUrl: string;
  aliasInput: string;
  expiresInput: string;
}

const QR_COLOR_SWATCHES: ReadonlyArray<{ hex: string; label: string }> = [
  { hex: "#000000", label: "Black" },
  { hex: "#e85d2a", label: "Rust Orange" },
  { hex: "#d93829", label: "Crimson" },
  { hex: "#1f8b4c", label: "Emerald" },
  { hex: "#1e7fd9", label: "Ocean Blue" },
  { hex: "#2563eb", label: "Cobalt" },
  { hex: "#7c3aed", label: "Violet" },
  { hex: "#db2777", label: "Rose" },
];

export function App() {
  const [mode, setMode] = useState<CreateMode>("link");
  const [longUrl, setLongUrl] = useState("");
  const [alias, setAlias] = useState("");
  const [expiresLocal, setExpiresLocal] = useState("");
  const [showQrOptions, setShowQrOptions] = useState(false);

  // QR styling state (applies live to both preview and backend SVG/PNG output).
  const [qrColor, setQrColor] = useState("#000000");
  const [qrPattern, setQrPattern] = useState<QrPattern>("square");
  const [qrCorners, setQrCorners] = useState<QrCorners>("square");
  const [qrFrame, setQrFrame] = useState<QrFrame>("none");

  const [submitting, setSubmitting] = useState(false);
  const [mintError, setMintError] = useState<ErrorNotice | null>(null);
  const [invalidField, setInvalidField] = useState<FormField | null>(null);
  const [retryCountdown, setRetryCountdown] = useState<number>(0);

  // Separate result states so Short Link and QR Code flows never overlap.
  const [linkAction, setLinkAction] = useState<LinkSubmitAction>("link");
  const [splitMenuOpen, setSplitMenuOpen] = useState(false);
  const splitMenuRef = useRef<HTMLDivElement | null>(null);
  const [linkResults, setLinkResults] = useState<ShortLinkResultItem[]>([]);
  const [qrResult, setQrResult] = useState<QrResult | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const [view, setView] = useState<PageView>("home");
  const [currentUser, setCurrentUser] = useState<UserResponse | null>(null);
  const [authModalOpen, setAuthModalOpen] = useState(false);
  const [myLinks, setMyLinks] = useState<UrlItem[]>([]);
  const [myLinksCursor, setMyLinksCursor] = useState<string | null>(null);
  const [myLinksLoading, setMyLinksLoading] = useState(false);
  const [myLinksError, setMyLinksError] = useState<string | null>(null);

  const [lookupInput, setLookupInput] = useState("");
  const [statsLoading, setStatsLoading] = useState(false);
  const [statsError, setStatsError] = useState<ErrorNotice | null>(null);
  const [stats, setStats] = useState<UrlStatsResponse | null>(null);

  const qrStyle: QrStyleOptions = {
    color: qrColor,
    pattern: qrPattern,
    corners: qrCorners,
    frame: qrFrame,
  };

  const isQrCurrent =
    qrResult !== null &&
    longUrl.trim() === qrResult.destinationUrl &&
    alias.trim() === qrResult.aliasInput &&
    expiresLocal === qrResult.expiresInput;

  function handleGenerateMore() {
    setQrResult(null);
    setLongUrl("");
    setAlias("");
    setExpiresLocal("");
    setMintError(null);
    setInvalidField(null);
  }

  async function loadMyLinks(cursor: string | null = null, append = false) {
    setMyLinksLoading(true);
    setMyLinksError(null);
    try {
      const page = await listUserUrls({ limit: 20, cursor });
      setMyLinks((prev) => (append ? [...prev, ...page.items] : page.items));
      setMyLinksCursor(page.next_cursor ?? null);
    } catch (err) {
      setMyLinksError(toUserErrorMessage(err));
    } finally {
      setMyLinksLoading(false);
    }
  }

  useEffect(() => {
    let active = true;
    getCurrentUser()
      .then((user) => {
        if (!active) {
          return;
        }
        setCurrentUser(user);
        if (user) {
          void loadMyLinks(null, false);
        }
      })
      .catch(() => {
        // Keep anonymous mode if auth check fails transiently.
      });
    return () => {
      active = false;
    };
  }, []);

  function handleAuthenticated(user: UserResponse) {
    setCurrentUser(user);
    void loadMyLinks(null, false);
  }

  async function handleSignOut() {
    try {
      await logoutUser();
    } finally {
      setCurrentUser(null);
      setView("home");
      setLinkAction("link");
      setSplitMenuOpen(false);
      setMyLinks([]);
      setMyLinksCursor(null);
      setMyLinksError(null);
    }
  }

  useEffect(() => {
    if (!splitMenuOpen) {
      return;
    }
    const handleOutsideClick = (event: MouseEvent) => {
      if (
        splitMenuRef.current &&
        !splitMenuRef.current.contains(event.target as Node)
      ) {
        setSplitMenuOpen(false);
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setSplitMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", handleOutsideClick);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handleOutsideClick);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [splitMenuOpen]);

  async function handleDeleteMyLink(shortCode: string) {
    setMyLinksError(null);
    try {
      await deleteShortUrl(shortCode);
      setMyLinks((prev) => prev.filter((item) => item.short_code !== shortCode));
      if (stats?.short_code === shortCode) {
        setStats(null);
      }
    } catch (err) {
      setMyLinksError(toUserErrorMessage(err));
    }
  }

  useEffect(() => {
    if (retryCountdown <= 0) {
      return;
    }
    const timer = window.setInterval(() => {
      setRetryCountdown((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [retryCountdown]);

  async function handleCopy(text: string, key: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      window.setTimeout(() => {
        setCopiedKey((current) => (current === key ? null : current));
      }, 1800);
    } catch {
      // Clipboard API may be unavailable in non-secure contexts.
    }
  }

  async function fetchStatsForCode(rawInput: string) {
    const code = extractShortCode(rawInput);
    if (!code) {
      setStatsError({
        isRateLimit: false,
        message: "Enter a short code or short URL.",
      });
      return;
    }
    setLookupInput(code);
    setStatsLoading(true);
    setStatsError(null);
    try {
      const data = await getShortUrlStats(code);
      setStats(data);
    } catch (err) {
      setStats(null);
      setStatsError({ isRateLimit: false, message: toUserErrorMessage(err) });
    } finally {
      setStatsLoading(false);
    }
  }

  function handleModeSwitch(nextMode: CreateMode) {
    setMode(nextMode);
    setSplitMenuOpen(false);
    setMintError(null);
    setInvalidField(null);
  }

  async function handleMintSubmit(event: FormEvent) {
    event.preventDefault();
    setSplitMenuOpen(false);

    if (mode === "qr" && !currentUser) {
      setAuthModalOpen(true);
      return;
    }

    setMintError(null);
    setInvalidField(null);
    if (mode === "qr") {
      setQrResult(null);
    }

    const trimmedUrl = longUrl.trim();
    if (!trimmedUrl) {
      setInvalidField("longUrl");
      setMintError({
        isRateLimit: false,
        message: "Please enter a destination URL.",
      });
      return;
    }

    const trimmedAlias = alias.trim();
    const expiresAt = toUtcRfc3339(expiresLocal);

    setSubmitting(true);
    try {
      const created = await createShortUrl({
        long_url: trimmedUrl,
        alias: trimmedAlias.length > 0 ? trimmedAlias : null,
        expires_at: expiresAt,
      });

      const code = extractShortCode(created.short_url);
      if (mode === "link") {
        const includeQr = Boolean(currentUser) && linkAction === "link_and_qr";
        setLinkResults((prev) => [
          {
            shortCode: code,
            shortUrl: created.short_url,
            longUrl: trimmedUrl,
            includeQr,
          },
          ...prev.filter((item) => item.shortCode !== code),
        ]);
        setLongUrl("");
        setAlias("");
        setExpiresLocal("");
      } else {
        setQrResult({
          shortCode: code,
          destinationUrl: trimmedUrl,
          aliasInput: trimmedAlias,
          expiresInput: expiresLocal,
        });
      }
      if (currentUser) {
        void loadMyLinks(null, false);
        void fetchStatsForCode(code);
      } else {
        saveLedgerEntry({
          shortCode: code,
          shortUrl: created.short_url,
          longUrl: trimmedUrl,
          createdAt: new Date().toISOString(),
          expiresAt,
        });
      }
    } catch (err) {
      setInvalidField(getErrorField(err));
      if (err instanceof ApiClientError) {
        setMintError({
          isRateLimit: err.status === 429,
          message: toUserErrorMessage(err),
        });
        if (err.status === 429 && err.retryAfterSeconds) {
          setRetryCountdown(err.retryAfterSeconds);
        }
      } else {
        setMintError({ isRateLimit: false, message: toUserErrorMessage(err) });
      }
    } finally {
      setSubmitting(false);
    }
  }

  function handleLookupSubmit(event: FormEvent) {
    event.preventDefault();
    void fetchStatsForCode(lookupInput);
  }

  return (
    <div className="shell">
      <header className="topbar">
        <button
          type="button"
          className="brand-lockup brand-lockup--btn"
          onClick={() => setView("home")}
        >
          <img
            src={brandIcon}
            alt="rust-gon logo"
            className="brand-logo"
            width={68}
            height={68}
          />
          <div className="brand-block">
            <span className="eyebrow">rust-gon</span>
            <h1 className="brand-title">Shorten &amp; Track Links</h1>
          </div>
        </button>
        <div className="topbar-actions">
          {currentUser ? (
            <>
              <button
                type="button"
                className={`account-email-btn ${view === "profile" ? "account-email-btn--active" : ""}`}
                title={`Open profile (${currentUser.email})`}
                onClick={() => setView("profile")}
              >
                {currentUser.email}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => void handleSignOut()}
              >
                Sign Out
              </button>
            </>
          ) : (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => setAuthModalOpen(true)}
            >
              Sign In
            </button>
          )}
        </div>
      </header>

      <main className="deck">
        {view === "profile" && currentUser ? (
          <ProfileView
            user={currentUser}
            onBack={() => setView("home")}
            lookupInput={lookupInput}
            onLookupInputChange={(val) => {
              setLookupInput(val);
              if (statsError) {
                setStatsError(null);
              }
            }}
            statsLoading={statsLoading}
            statsError={statsError?.message ?? null}
            stats={stats}
            onLookupSubmit={handleLookupSubmit}
            onFetchStatsForCode={(code) => void fetchStatsForCode(code)}
            myLinks={myLinks}
            myLinksCursor={myLinksCursor}
            myLinksLoading={myLinksLoading}
            myLinksError={myLinksError}
            copiedKey={copiedKey}
            onCopy={(text, key) => void handleCopy(text, key)}
            onRefreshLinks={() => void loadMyLinks(null, false)}
            onLoadMoreLinks={() => void loadMyLinks(myLinksCursor, true)}
            onDeleteLink={(code) => void handleDeleteMyLink(code)}
          />
        ) : (
        <section className="panel" aria-labelledby="mint-heading">
          <div className="mode-tabs" role="tablist" aria-label="Creation mode">
            <button
              type="button"
              role="tab"
              aria-selected={mode === "link"}
              className={`mode-tab ${mode === "link" ? "mode-tab--active" : ""}`}
              onClick={() => handleModeSwitch("link")}
            >
              <svg
                width="16"
                height="16"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
                <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
              </svg>
              <span>Short Link</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={mode === "qr"}
              className={`mode-tab ${mode === "qr" ? "mode-tab--active" : ""}`}
              onClick={() => handleModeSwitch("qr")}
            >
              <svg
                width="16"
                height="16"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <rect x="3" y="3" width="7" height="7" rx="1" />
                <rect x="14" y="3" width="7" height="7" rx="1" />
                <rect x="3" y="14" width="7" height="7" rx="1" />
                <path d="M14 14h3v3h-3z" />
                <path d="M20 14v.01" />
                <path d="M20 20h.01" />
                <path d="M14 20h3" />
                <path d="M20 17v1" />
              </svg>
              <span>QR Code</span>
            </button>
          </div>

          {mode === "link" ? (
            <>
              <div className="panel-header">
                <h2 id="mint-heading" className="panel-title">
                  Create Short Link
                </h2>
              </div>

              <form className="form-grid" onSubmit={handleMintSubmit} noValidate>
                <div className="field">
                  <label htmlFor="long-url-input">
                    <span>Destination URL</span>
                    <span className="field-hint">https:// or http://</span>
                  </label>
                  <div
                    className={`url-bar ${invalidField === "longUrl" ? "url-bar--error" : ""}`}
                  >
                    <input
                      id="long-url-input"
                      className="url-bar-input"
                      aria-invalid={invalidField === "longUrl"}
                      type="url"
                      required
                      placeholder="Place your long link here"
                      value={longUrl}
                      onChange={(e) => {
                        setLongUrl(e.target.value);
                        if (invalidField === "longUrl") {
                          setInvalidField(null);
                          setMintError(null);
                        }
                      }}
                    />
                    {currentUser ? (
                      <div className="url-bar-split" ref={splitMenuRef}>
                        <button
                          type="submit"
                          className="url-bar-btn url-bar-btn--main"
                          disabled={submitting || retryCountdown > 0}
                        >
                          {retryCountdown > 0
                            ? `Wait (${retryCountdown}s)`
                            : submitting
                              ? "Shortening..."
                              : linkAction === "link_and_qr"
                                ? "Shorten & QR"
                                : "Shorten URL"}
                        </button>
                        <span className="url-bar-divider" aria-hidden="true" />
                        <button
                          type="button"
                          className="url-bar-caret"
                          aria-label="More shorten options"
                          aria-haspopup="menu"
                          aria-expanded={splitMenuOpen}
                          disabled={submitting || retryCountdown > 0}
                          onClick={() => setSplitMenuOpen((prev) => !prev)}
                        >
                          <svg
                            width="16"
                            height="16"
                            viewBox="0 0 24 24"
                            fill="none"
                            stroke="currentColor"
                            strokeWidth="2.4"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                            aria-hidden="true"
                          >
                            <polyline points="6 9 12 15 18 9" />
                          </svg>
                        </button>
                        {splitMenuOpen && (
                          <div className="split-menu" role="menu">
                            <button
                              type="button"
                              role="menuitemradio"
                              aria-checked={linkAction === "link"}
                              className={`split-menu-item ${
                                linkAction === "link"
                                  ? "split-menu-item--active"
                                  : ""
                              }`}
                              onClick={() => {
                                setLinkAction("link");
                                setSplitMenuOpen(false);
                              }}
                            >
                              <svg
                                width="16"
                                height="16"
                                viewBox="0 0 24 24"
                                fill="none"
                                stroke="currentColor"
                                strokeWidth="2"
                                strokeLinecap="round"
                                strokeLinejoin="round"
                                aria-hidden="true"
                              >
                                <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
                                <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
                              </svg>
                              <span className="split-menu-copy">
                                <span className="split-menu-title">
                                  Shorten URL
                                </span>
                                <span className="split-menu-desc">
                                  Create a short link only
                                </span>
                              </span>
                            </button>
                            <button
                              type="button"
                              role="menuitemradio"
                              aria-checked={linkAction === "link_and_qr"}
                              className={`split-menu-item ${
                                linkAction === "link_and_qr"
                                  ? "split-menu-item--active"
                                  : ""
                              }`}
                              onClick={() => {
                                setLinkAction("link_and_qr");
                                setSplitMenuOpen(false);
                              }}
                            >
                              <svg
                                width="16"
                                height="16"
                                viewBox="0 0 24 24"
                                fill="none"
                                stroke="currentColor"
                                strokeWidth="2"
                                strokeLinecap="round"
                                strokeLinejoin="round"
                                aria-hidden="true"
                              >
                                <rect x="3" y="3" width="7" height="7" rx="1" />
                                <rect x="14" y="3" width="7" height="7" rx="1" />
                                <rect x="3" y="14" width="7" height="7" rx="1" />
                                <path d="M14 14h3v3h-3z" />
                                <path d="M20 14v.01" />
                                <path d="M20 20h.01" />
                                <path d="M14 20h3" />
                                <path d="M20 17v1" />
                              </svg>
                              <span className="split-menu-copy">
                                <span className="split-menu-title">
                                  Shorten URL &amp; QR Code
                                </span>
                                <span className="split-menu-desc">
                                  Generate both link and downloadable QR
                                </span>
                              </span>
                            </button>
                          </div>
                        )}
                      </div>
                    ) : (
                      <button
                        type="submit"
                        className="url-bar-btn"
                        disabled={submitting || retryCountdown > 0}
                      >
                        {retryCountdown > 0
                          ? `Wait (${retryCountdown}s)`
                          : submitting
                            ? "Shortening..."
                            : "Shorten URL"}
                      </button>
                    )}
                  </div>
                  {mintError && invalidField === "longUrl" && (
                    <p className="field-error" role="alert">
                      {mintError.message}
                    </p>
                  )}
                </div>

                <div className="field-row">
                  <div className="field">
                    <label htmlFor="alias-input">
                      <span>Custom Alias</span>
                      <span className="field-hint">optional · 3–64 chars</span>
                    </label>
                    <input
                      id="alias-input"
                      className={`input ${invalidField === "alias" ? "input--error" : ""}`}
                      aria-invalid={invalidField === "alias"}
                      type="text"
                      placeholder="demo-link"
                      value={alias}
                      onChange={(e) => {
                        setAlias(e.target.value);
                        if (invalidField === "alias") {
                          setInvalidField(null);
                          setMintError(null);
                        }
                      }}
                    />
                    {mintError && invalidField === "alias" && (
                      <p className="field-error" role="alert">
                        {mintError.message}
                      </p>
                    )}
                  </div>

                  <div className="field">
                    <label htmlFor="expires-input">
                      <span>Expires At</span>
                      <span className="field-hint">optional</span>
                    </label>
                    <input
                      id="expires-input"
                      className={`input ${invalidField === "expiresAt" ? "input--error" : ""}`}
                      aria-invalid={invalidField === "expiresAt"}
                      type="datetime-local"
                      value={expiresLocal}
                      onChange={(e) => {
                        setExpiresLocal(e.target.value);
                        if (invalidField === "expiresAt") {
                          setInvalidField(null);
                          setMintError(null);
                        }
                      }}
                    />
                    {mintError && invalidField === "expiresAt" && (
                      <p className="field-error" role="alert">
                        {mintError.message}
                      </p>
                    )}
                  </div>
                </div>

                {mintError && invalidField === null && (
                  <p
                    className={`field-error ${mintError.isRateLimit ? "field-error--warn" : ""}`}
                    role="alert"
                  >
                    {mintError.message}
                  </p>
                )}
              </form>

              {linkResults.length > 0 && (
                <div className="short-results-box" aria-live="polite">
                  <ul className="short-results-list">
                    {linkResults.map((item) => (
                      <li
                        key={item.shortCode}
                        className={`short-result-item ${
                          item.includeQr ? "short-result-item--with-qr" : ""
                        }`}
                      >
                        <div className="short-result-row">
                          <span className="short-result-long" title={item.longUrl}>
                            {item.longUrl}
                          </span>
                          <div className="short-result-pill">
                            <svg
                              className="short-result-icon"
                              width="15"
                              height="15"
                              viewBox="0 0 24 24"
                              fill="none"
                              stroke="currentColor"
                              strokeWidth="2"
                              strokeLinecap="round"
                              strokeLinejoin="round"
                              aria-hidden="true"
                            >
                              <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
                              <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
                            </svg>
                            <a
                              className="short-result-link"
                              href={item.shortUrl}
                              target="_blank"
                              rel="noopener noreferrer"
                            >
                              {item.shortUrl}
                            </a>
                            <button
                              type="button"
                              className="short-result-copy-btn"
                              aria-label={`Copy ${item.shortUrl}`}
                              title={
                                copiedKey === `short-${item.shortCode}`
                                  ? "Copied!"
                                  : "Copy short URL"
                              }
                              onClick={() =>
                                void handleCopy(
                                  item.shortUrl,
                                  `short-${item.shortCode}`,
                                )
                              }
                            >
                              {copiedKey === `short-${item.shortCode}` ? (
                                <svg
                                  width="15"
                                  height="15"
                                  viewBox="0 0 24 24"
                                  fill="none"
                                  stroke="currentColor"
                                  strokeWidth="2.4"
                                  strokeLinecap="round"
                                  strokeLinejoin="round"
                                  aria-hidden="true"
                                >
                                  <polyline points="20 6 9 17 4 12" />
                                </svg>
                              ) : (
                                <svg
                                  width="15"
                                  height="15"
                                  viewBox="0 0 24 24"
                                  fill="none"
                                  stroke="currentColor"
                                  strokeWidth="2"
                                  strokeLinecap="round"
                                  strokeLinejoin="round"
                                  aria-hidden="true"
                                >
                                  <rect x="9" y="9" width="13" height="13" rx="2" ry="2" />
                                  <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
                                </svg>
                              )}
                            </button>
                          </div>
                        </div>

                        {item.includeQr && (
                          <div className="short-result-qr-strip">
                            <div className="short-result-qr-thumb">
                              <img
                                src={getQrCodeUrl(item.shortCode, "svg", 256)}
                                alt={`QR code for ${item.shortUrl}`}
                                width={64}
                                height={64}
                              />
                            </div>
                            <div className="short-result-qr-meta">
                              <span className="short-result-qr-title">
                                QR Code Ready
                              </span>
                              <div className="short-result-qr-actions">
                                <a
                                  className="btn btn-secondary btn-sm"
                                  href={getQrCodeUrl(
                                    item.shortCode,
                                    "png",
                                    512,
                                    true,
                                  )}
                                  download
                                >
                                  Download PNG
                                </a>
                                <a
                                  className="btn btn-ghost btn-sm"
                                  href={getQrCodeUrl(
                                    item.shortCode,
                                    "svg",
                                    512,
                                    true,
                                  )}
                                  download
                                >
                                  Download SVG
                                </a>
                              </div>
                            </div>
                          </div>
                        )}
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </>
          ) : (
            <div className="qr-studio">
              <form
                id="qr-form"
                className="qr-controls"
                onSubmit={handleMintSubmit}
                noValidate
              >
                <div className="panel-header">
                  <h2 id="mint-heading" className="panel-title">
                    Create a QR Code
                  </h2>
                </div>

                <div className="qr-step">
                  <label htmlFor="qr-url-input" className="qr-step-title">
                    1. Enter your URL destination
                  </label>
                  <input
                    id="qr-url-input"
                    className={`input ${invalidField === "longUrl" ? "input--error" : ""}`}
                    aria-invalid={invalidField === "longUrl"}
                    type="url"
                    required
                    placeholder="https://example.com/my-long-url"
                    value={longUrl}
                    onChange={(e) => {
                      setLongUrl(e.target.value);
                      if (invalidField === "longUrl") {
                        setInvalidField(null);
                        setMintError(null);
                      }
                    }}
                  />
                  {mintError && invalidField === "longUrl" && (
                    <p className="field-error" role="alert">
                      {mintError.message}
                    </p>
                  )}
                  <button
                    type="button"
                    className="qr-options-toggle"
                    aria-expanded={showQrOptions}
                    onClick={() => setShowQrOptions((prev) => !prev)}
                  >
                    <span>{showQrOptions ? "− Hide options" : "+ Custom alias & expiry"}</span>
                  </button>
                  {showQrOptions && (
                    <div className="field-row">
                      <div className="field">
                        <label htmlFor="qr-alias-input">
                          <span>Custom Alias</span>
                          <span className="field-hint">optional</span>
                        </label>
                        <input
                          id="qr-alias-input"
                          className={`input ${invalidField === "alias" ? "input--error" : ""}`}
                          aria-invalid={invalidField === "alias"}
                          type="text"
                          placeholder="demo-qr"
                          value={alias}
                          onChange={(e) => {
                            setAlias(e.target.value);
                            if (invalidField === "alias") {
                              setInvalidField(null);
                              setMintError(null);
                            }
                          }}
                        />
                        {mintError && invalidField === "alias" && (
                          <p className="field-error" role="alert">
                            {mintError.message}
                          </p>
                        )}
                      </div>
                      <div className="field">
                        <label htmlFor="qr-expires-input">
                          <span>Expires At</span>
                          <span className="field-hint">optional</span>
                        </label>
                        <input
                          id="qr-expires-input"
                          className={`input ${invalidField === "expiresAt" ? "input--error" : ""}`}
                          aria-invalid={invalidField === "expiresAt"}
                          type="datetime-local"
                          value={expiresLocal}
                          onChange={(e) => {
                            setExpiresLocal(e.target.value);
                            if (invalidField === "expiresAt") {
                              setInvalidField(null);
                              setMintError(null);
                            }
                          }}
                        />
                        {mintError && invalidField === "expiresAt" && (
                          <p className="field-error" role="alert">
                            {mintError.message}
                          </p>
                        )}
                      </div>
                    </div>
                  )}
                </div>

                <div className="qr-step">
                  <h3 className="qr-step-title">2. Select a style (optional)</h3>
                  <div className="qr-style-groups">
                    <div className="qr-style-group">
                      <span className="qr-style-label">Pattern</span>
                      <div className="qr-option-row">
                        <button
                          type="button"
                          className={`qr-option-btn ${qrPattern === "square" ? "qr-option-btn--active" : ""}`}
                          aria-label="Square pattern"
                          aria-pressed={qrPattern === "square"}
                          onClick={() => setQrPattern("square")}
                        >
                          <svg width="24" height="24" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                            <rect x="3" y="3" width="5" height="5" />
                            <rect x="10" y="3" width="5" height="5" />
                            <rect x="3" y="10" width="5" height="5" />
                            <rect x="10" y="16" width="5" height="5" />
                            <rect x="16" y="10" width="5" height="5" />
                            <rect x="16" y="16" width="5" height="5" />
                          </svg>
                        </button>
                        <button
                          type="button"
                          className={`qr-option-btn ${qrPattern === "rounded" ? "qr-option-btn--active" : ""}`}
                          aria-label="Rounded pattern"
                          aria-pressed={qrPattern === "rounded"}
                          onClick={() => setQrPattern("rounded")}
                        >
                          <svg width="24" height="24" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                            <rect x="3" y="3" width="5" height="5" rx="1.6" />
                            <rect x="10" y="3" width="5" height="5" rx="1.6" />
                            <rect x="3" y="10" width="5" height="5" rx="1.6" />
                            <rect x="10" y="16" width="5" height="5" rx="1.6" />
                            <rect x="16" y="10" width="5" height="5" rx="1.6" />
                            <rect x="16" y="16" width="5" height="5" rx="1.6" />
                          </svg>
                        </button>
                        <button
                          type="button"
                          className={`qr-option-btn ${qrPattern === "dots" ? "qr-option-btn--active" : ""}`}
                          aria-label="Dots pattern"
                          aria-pressed={qrPattern === "dots"}
                          onClick={() => setQrPattern("dots")}
                        >
                          <svg width="24" height="24" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                            <circle cx="5.5" cy="5.5" r="2.5" />
                            <circle cx="12.5" cy="5.5" r="2.5" />
                            <circle cx="5.5" cy="12.5" r="2.5" />
                            <circle cx="12.5" cy="18.5" r="2.5" />
                            <circle cx="18.5" cy="12.5" r="2.5" />
                            <circle cx="18.5" cy="18.5" r="2.5" />
                          </svg>
                        </button>
                      </div>
                    </div>

                    <div className="qr-style-group">
                      <span className="qr-style-label">Corners</span>
                      <div className="qr-option-row">
                        <button
                          type="button"
                          className={`qr-option-btn ${qrCorners === "square" ? "qr-option-btn--active" : ""}`}
                          aria-label="Square corners"
                          aria-pressed={qrCorners === "square"}
                          onClick={() => setQrCorners("square")}
                        >
                          <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" aria-hidden="true">
                            <rect x="4" y="4" width="16" height="16" />
                            <rect x="9" y="9" width="6" height="6" fill="currentColor" stroke="none" />
                          </svg>
                        </button>
                        <button
                          type="button"
                          className={`qr-option-btn ${qrCorners === "rounded" ? "qr-option-btn--active" : ""}`}
                          aria-label="Rounded corners"
                          aria-pressed={qrCorners === "rounded"}
                          onClick={() => setQrCorners("rounded")}
                        >
                          <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" aria-hidden="true">
                            <rect x="4" y="4" width="16" height="16" rx="4.5" />
                            <rect x="9" y="9" width="6" height="6" rx="1.8" fill="currentColor" stroke="none" />
                          </svg>
                        </button>
                      </div>
                    </div>
                  </div>
                </div>

                <div className="qr-step">
                  <h3 className="qr-step-title">3. Choose your color (optional)</h3>
                  <div className="qr-swatch-row">
                    {QR_COLOR_SWATCHES.map((swatch) => (
                      <button
                        key={swatch.hex}
                        type="button"
                        className={`qr-swatch ${qrColor === swatch.hex ? "qr-swatch--active" : ""}`}
                        style={{ backgroundColor: swatch.hex }}
                        aria-label={`Color ${swatch.label}`}
                        aria-pressed={qrColor === swatch.hex}
                        onClick={() => setQrColor(swatch.hex)}
                      />
                    ))}
                  </div>
                </div>

                <div className="qr-step">
                  <h3 className="qr-step-title">4. Select a frame (optional)</h3>
                  <div className="qr-option-row">
                    <button
                      type="button"
                      className={`qr-option-btn qr-frame-btn ${qrFrame === "none" ? "qr-option-btn--active" : ""}`}
                      aria-label="No frame"
                      aria-pressed={qrFrame === "none"}
                      onClick={() => setQrFrame("none")}
                    >
                      <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" aria-hidden="true">
                        <path d="M5 5l14 14M19 5L5 19" />
                      </svg>
                    </button>
                    <button
                      type="button"
                      className={`qr-option-btn qr-frame-btn ${qrFrame === "border" ? "qr-option-btn--active" : ""}`}
                      aria-label="Border frame"
                      aria-pressed={qrFrame === "border"}
                      onClick={() => setQrFrame("border")}
                    >
                      <svg width="34" height="34" viewBox="0 0 36 36" fill="none" stroke="currentColor" strokeWidth="2.2" aria-hidden="true">
                        <rect x="6" y="6" width="24" height="24" rx="2.5" />
                      </svg>
                    </button>
                    <button
                      type="button"
                      className={`qr-option-btn qr-frame-btn ${qrFrame === "scan_me" ? "qr-option-btn--active" : ""}`}
                      aria-label="Scan Me frame"
                      aria-pressed={qrFrame === "scan_me"}
                      onClick={() => setQrFrame("scan_me")}
                    >
                      <svg width="44" height="48" viewBox="0 0 44 48" fill="none" aria-hidden="true">
                        <rect x="9" y="4" width="26" height="26" rx="2.5" stroke="currentColor" strokeWidth="2" />
                        <text x="22" y="42" textAnchor="middle" fill="currentColor" fontSize="8" fontWeight="700" fontFamily="system-ui, sans-serif">SCAN ME</text>
                      </svg>
                    </button>
                  </div>
                </div>

                {mintError && invalidField === null && (
                  <p
                    className={`field-error ${mintError.isRateLimit ? "field-error--warn" : ""}`}
                    role="alert"
                  >
                    {mintError.message}
                  </p>
                )}
              </form>

              <aside className="qr-preview-pane" aria-live="polite">
                <div className="qr-preview-card">
                  {qrResult ? (
                    <img
                      src={getQrCodeUrl(qrResult.shortCode, "svg", 256, false, qrStyle)}
                      alt={`QR code for ${qrResult.destinationUrl}`}
                      width={204}
                      height={204}
                    />
                  ) : (
                    <QrPreviewGraphic
                      color={qrColor}
                      pattern={qrPattern}
                      corners={qrCorners}
                      frame={qrFrame}
                    />
                  )}
                </div>

                <p className="qr-preview-note">
                  {qrResult
                    ? "Your QR Code is ready to download."
                    : currentUser
                      ? "Note: This is a standard QR Code preview."
                      : "Sign in to generate and track custom QR codes."}
                </p>

                {!isQrCurrent && (
                  <button
                    type="submit"
                    form="qr-form"
                    className="btn btn-primary qr-cta-btn"
                    disabled={submitting || retryCountdown > 0}
                  >
                    {retryCountdown > 0
                      ? `Please wait (${retryCountdown}s)`
                      : submitting
                        ? "Generating..."
                        : currentUser
                          ? "Generate QR Code →"
                          : "Sign in to Generate QR →"}
                  </button>
                )}

                {qrResult && (
                  <>
                    <div className="qr-download-row">
                      <a
                        className="btn btn-primary"
                        href={getQrCodeUrl(qrResult.shortCode, "png", 512, true, qrStyle)}
                        download
                      >
                        Download PNG
                      </a>
                      <a
                        className="btn btn-secondary"
                        href={getQrCodeUrl(qrResult.shortCode, "svg", 512, true, qrStyle)}
                        download
                      >
                        Download SVG
                      </a>
                    </div>
                    <button
                      type="button"
                      className="btn btn-ghost qr-cta-btn"
                      onClick={handleGenerateMore}
                    >
                      Generate more
                    </button>
                  </>
                )}
              </aside>
            </div>
          )}
        </section>
        )}
      </main>

      <AuthModal
        isOpen={authModalOpen}
        onClose={() => setAuthModalOpen(false)}
        onAuthenticated={handleAuthenticated}
      />
    </div>
  );
}
