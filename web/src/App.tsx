import { FormEvent, useEffect, useState } from "react";
import brandIcon from "./assets/icons/favicon-192x192.png";
import {
  ApiClientError,
  createShortUrl,
  getShortUrlStats,
  type CreateUrlResponse,
  type UrlStatsResponse,
} from "./api/client";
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

interface ErrorNotice {
  isRateLimit: boolean;
  message: string;
}

export function App() {
  const [longUrl, setLongUrl] = useState("");
  const [alias, setAlias] = useState("");
  const [expiresLocal, setExpiresLocal] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [mintError, setMintError] = useState<ErrorNotice | null>(null);
  const [invalidField, setInvalidField] = useState<FormField | null>(null);
  const [retryCountdown, setRetryCountdown] = useState<number>(0);
  const [mintResult, setMintResult] = useState<CreateUrlResponse | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const [ledger, setLedger] = useState<LedgerEntry[]>(() => loadLedger());

  const [lookupInput, setLookupInput] = useState("");
  const [statsLoading, setStatsLoading] = useState(false);
  const [statsError, setStatsError] = useState<ErrorNotice | null>(null);
  const [stats, setStats] = useState<UrlStatsResponse | null>(null);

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

  async function handleMintSubmit(event: FormEvent) {
    event.preventDefault();
    setMintError(null);
    setInvalidField(null);
    setMintResult(null);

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
      setMintResult(created);
      setLedger(
        saveLedgerEntry({
          shortCode: code,
          shortUrl: created.short_url,
          longUrl: trimmedUrl,
          createdAt: new Date().toISOString(),
          expiresAt,
        }),
      );
      setAlias("");
      setExpiresLocal("");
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
            width={44}
            height={44}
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
              <input
                id="long-url-input"
                className={`input ${invalidField === "longUrl" ? "input--error" : ""}`}
                aria-invalid={invalidField === "longUrl"}
                type="url"
                required
                placeholder="https://example.com/your-long-link"
                value={longUrl}
                onChange={(e) => {
                  setLongUrl(e.target.value);
                  if (invalidField === "longUrl") {
                    setInvalidField(null);
                  }
                }}
              />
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
                    }
                  }}
                />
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
                    }
                  }}
                />
              </div>
            </div>

            <button
              type="submit"
              className="btn btn-primary"
              disabled={submitting || retryCountdown > 0}
            >
              {retryCountdown > 0
                ? `Please wait (${retryCountdown}s)`
                : submitting
                  ? "Shortening..."
                  : "Shorten Link"}
            </button>
          </form>

          {mintError && (
            <div
              className={`alert ${mintError.isRateLimit ? "alert--warn" : ""}`}
              role="alert"
              aria-live="polite"
            >
              <span className="alert-code">
                {mintError.isRateLimit
                  ? "Too Many Requests"
                  : "Unable to Shorten"}
              </span>
              <span>{mintError.message}</span>
            </div>
          )}

          {mintResult && (
            <div className="result-card" aria-live="polite">
              <span className="result-label">Short Link Ready</span>
              <div className="result-url">{mintResult.short_url}</div>
              <div className="result-actions">
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() =>
                    void handleCopy(mintResult.short_url, "mint-result")
                  }
                >
                  {copiedKey === "mint-result" ? "Copied!" : "Copy Short URL"}
                </button>
                <a
                  className="btn btn-secondary"
                  href={mintResult.short_url}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  Open Link
                </a>
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={() => void fetchStatsForCode(mintResult.short_url)}
                >
                  View Stats
                </button>
              </div>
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
              className="input"
              type="text"
              placeholder="Enter code or paste short URL"
              value={lookupInput}
              onChange={(e) => setLookupInput(e.target.value)}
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
            <div className="alert" role="alert" aria-live="polite">
              <span className="alert-code">Not Available</span>
              <span>{statsError.message}</span>
            </div>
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
