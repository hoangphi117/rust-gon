import { FormEvent, useEffect, useState } from "react";
import brandIcon from "./assets/icons/favicon-192x192.png";
import {
  ApiClientError,
  createShortUrl,
  getQrCodeUrl,
  getShortUrlStats,
  type CreateUrlResponse,
  type QrCorners,
  type QrFrame,
  type QrPattern,
  type QrStyleOptions,
  type UrlStatsResponse,
} from "./api/client";
import { QrPreviewGraphic } from "./components/QrPreviewGraphic";
import { extractShortCode, formatTimestamp, toUtcRfc3339 } from "./lib/format";
import {
  getErrorField,
  toUserErrorMessage,
  type FormField,
} from "./lib/errors";
import {
  clearLedger,
  loadLedger,
  removeLedgerEntry,
  saveLedgerEntry,
  type LedgerEntry,
} from "./lib/ledger";

type CreateMode = "link" | "qr";

interface ErrorNotice {
  isRateLimit: boolean;
  message: string;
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
  const [linkResult, setLinkResult] = useState<CreateUrlResponse | null>(null);
  const [qrResult, setQrResult] = useState<QrResult | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const [ledger, setLedger] = useState<LedgerEntry[]>(() => loadLedger());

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
    setMintError(null);
    setInvalidField(null);
  }

  async function handleMintSubmit(event: FormEvent) {
    event.preventDefault();
    setMintError(null);
    setInvalidField(null);
    if (mode === "link") {
      setLinkResult(null);
    } else {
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
        setLinkResult(created);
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
      setLedger(
        saveLedgerEntry({
          shortCode: code,
          shortUrl: created.short_url,
          longUrl: trimmedUrl,
          createdAt: new Date().toISOString(),
          expiresAt,
        }),
      );
      void fetchStatsForCode(code);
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
        <div className="brand-lockup">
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
        </div>
        <div className="spec-badge">
          <span className="pulse-dot" aria-hidden="true" />
          <span>Online</span>
        </div>
      </header>

      <main className="deck">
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

              {linkResult && (
                <div className="result-card" aria-live="polite">
                  <span className="result-label">Short Link Ready</span>
                  <div className="result-url">{linkResult.short_url}</div>
                  <div className="result-actions">
                    <button
                      type="button"
                      className="btn btn-primary"
                      onClick={() =>
                        void handleCopy(linkResult.short_url, "mint-result")
                      }
                    >
                      {copiedKey === "mint-result"
                        ? "Copied!"
                        : "Copy Short URL"}
                    </button>
                    <a
                      className="btn btn-secondary"
                      href={linkResult.short_url}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      Open Link
                    </a>
                  </div>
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
                    : "Note: This is a standard QR Code preview."}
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
                        : "Generate QR Code →"}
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

        <section
          className="panel panel--telemetry"
          aria-labelledby="telemetry-heading"
        >
          <div className="panel-header">
            <h2 id="telemetry-heading" className="panel-title">
              Click Insights
            </h2>
          </div>

          <form className="lookup-form" onSubmit={handleLookupSubmit}>
            <input
              aria-label="Short code or URL"
              className={`input ${statsError ? "input--error" : ""}`}
              aria-invalid={Boolean(statsError)}
              type="text"
              placeholder="Enter code or paste short URL"
              value={lookupInput}
              onChange={(e) => {
                setLookupInput(e.target.value);
                if (statsError) {
                  setStatsError(null);
                }
              }}
            />
            <button
              type="submit"
              className="btn btn-secondary"
              disabled={statsLoading}
            >
              {statsLoading ? "Loading..." : "Check"}
            </button>
          </form>

          {statsError && (
            <p className="field-error" role="alert">
              {statsError.message}
            </p>
          )}

          {stats && (
            <div className="stats-box" aria-live="polite">
              <div>
                <div className="panel-tag">
                  /{stats.short_code} · Total Clicks
                </div>
                <div className="stats-number">
                  {stats.total_clicks.toLocaleString()}
                </div>
              </div>
              <div className="stats-meta">
                <div>Last Clicked</div>
                <div>{formatTimestamp(stats.last_clicked_at)}</div>
              </div>
            </div>
          )}

          <div className="ledger-section">
            <div className="ledger-header">
              <span className="panel-tag">Recent Links ({ledger.length})</span>
              {ledger.length > 0 && (
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={() => setLedger(clearLedger())}
                >
                  Clear All
                </button>
              )}
            </div>

            {ledger.length === 0 ? (
              <div className="empty-state">
                No shortened links saved in this browser yet.
              </div>
            ) : (
              <ul className="ledger-list">
                {ledger.map((item) => (
                  <li
                    key={item.shortCode}
                    className={`ledger-item ${
                      stats?.short_code === item.shortCode
                        ? "ledger-item--active"
                        : ""
                    }`}
                  >
                    <div className="ledger-info">
                      <span className="ledger-code">/{item.shortCode}</span>
                      <span className="ledger-long" title={item.longUrl}>
                        {item.longUrl}
                      </span>
                    </div>
                    <div className="ledger-actions">
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() =>
                          void handleCopy(item.shortUrl, item.shortCode)
                        }
                      >
                        {copiedKey === item.shortCode ? "Copied" : "Copy"}
                      </button>
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() => void fetchStatsForCode(item.shortCode)}
                      >
                        Stats
                      </button>
                      <button
                        type="button"
                        className="btn btn-ghost"
                        aria-label={`Remove ${item.shortCode}`}
                        onClick={() =>
                          setLedger(removeLedgerEntry(item.shortCode))
                        }
                      >
                        ×
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>
      </main>
    </div>
  );
}
