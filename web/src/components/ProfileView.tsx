import { FormEvent, useEffect, useState } from 'react';
import {
  ApiClientError,
  changePassword,
  createApiKey,
  listApiKeys,
  revokeApiKey,
  type ApiKeySummary,
  type CreateApiKeyResponse,
  type UrlItem,
  type UrlStatsResponse,
  type UserResponse,
} from '../api/client';
import { toUserErrorMessage } from '../lib/errors';
import { formatTimestamp } from '../lib/format';
import { PasswordInput } from './PasswordInput';

export type ProfileSection = 'insights' | 'api-keys' | 'password';

type PasswordField = 'current' | 'next' | 'confirm' | null;

interface ProfileViewProps {
  user: UserResponse;
  onBack: () => void;
  lookupInput: string;
  onLookupInputChange: (value: string) => void;
  statsLoading: boolean;
  statsError: string | null;
  stats: UrlStatsResponse | null;
  onLookupSubmit: (event: FormEvent) => void;
  onFetchStatsForCode: (code: string) => void;
  myLinks: UrlItem[];
  myLinksCursor: string | null;
  myLinksLoading: boolean;
  myLinksError: string | null;
  copiedKey: string | null;
  onCopy: (text: string, key: string) => void;
  onRefreshLinks: () => void;
  onLoadMoreLinks: () => void;
  onDeleteLink: (shortCode: string) => void;
}

export function ProfileView({
  user,
  onBack,
  lookupInput,
  onLookupInputChange,
  statsLoading,
  statsError,
  stats,
  onLookupSubmit,
  onFetchStatsForCode,
  myLinks,
  myLinksCursor,
  myLinksLoading,
  myLinksError,
  copiedKey,
  onCopy,
  onRefreshLinks,
  onLoadMoreLinks,
  onDeleteLink,
}: ProfileViewProps) {
  const [section, setSection] = useState<ProfileSection>('insights');

  // API Keys state
  const [keys, setKeys] = useState<ApiKeySummary[]>([]);
  const [keysLoading, setKeysLoading] = useState(false);
  const [keyName, setKeyName] = useState('');
  const [keySubmitting, setKeySubmitting] = useState(false);
  const [createdKey, setCreatedKey] = useState<CreateApiKeyResponse | null>(null);
  const [keyError, setKeyError] = useState<string | null>(null);

  // Change Password state
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmNewPassword, setConfirmNewPassword] = useState('');
  const [pwSubmitting, setPwSubmitting] = useState(false);
  const [pwError, setPwError] = useState<string | null>(null);
  const [pwInvalidField, setPwInvalidField] = useState<PasswordField>(null);
  const [pwSuccess, setPwSuccess] = useState(false);

  useEffect(() => {
    if (section !== 'api-keys') {
      return;
    }
    let active = true;
    setKeysLoading(true);
    setKeyError(null);
    listApiKeys()
      .then((res) => {
        if (active) {
          setKeys(res.items);
        }
      })
      .catch((err) => {
        if (active) {
          setKeyError(toUserErrorMessage(err));
        }
      })
      .finally(() => {
        if (active) {
          setKeysLoading(false);
        }
      });
    return () => {
      active = false;
    };
  }, [section]);

  async function handleCreateKey(event: FormEvent) {
    event.preventDefault();
    setKeyError(null);
    const trimmed = keyName.trim();
    if (!trimmed) {
      setKeyError('Please enter a key name.');
      return;
    }
    setKeySubmitting(true);
    try {
      const created = await createApiKey({ name: trimmed });
      setCreatedKey(created);
      setKeyName('');
      setKeys((prev) => [
        {
          id: created.id,
          name: created.name,
          key_prefix: created.key_prefix,
          last_used_at: null,
          created_at: created.created_at,
        },
        ...prev,
      ]);
    } catch (err) {
      setKeyError(toUserErrorMessage(err));
    } finally {
      setKeySubmitting(false);
    }
  }

  async function handleRevokeKey(id: string) {
    setKeyError(null);
    try {
      await revokeApiKey(id);
      setKeys((prev) => prev.filter((item) => item.id !== id));
      if (createdKey?.id === id) {
        setCreatedKey(null);
      }
    } catch (err) {
      setKeyError(toUserErrorMessage(err));
    }
  }

  async function handleChangePassword(event: FormEvent) {
    event.preventDefault();
    setPwError(null);
    setPwInvalidField(null);
    setPwSuccess(false);

    if (!currentPassword) {
      setPwInvalidField('current');
      setPwError('Please enter your current password.');
      return;
    }
    if (newPassword.length < 8) {
      setPwInvalidField('next');
      setPwError('Password must be at least 8 characters long.');
      return;
    }
    if (newPassword !== confirmNewPassword) {
      setPwInvalidField('confirm');
      setPwError('Passwords do not match.');
      return;
    }

    setPwSubmitting(true);
    try {
      await changePassword({
        current_password: currentPassword,
        new_password: newPassword,
      });
      setCurrentPassword('');
      setNewPassword('');
      setConfirmNewPassword('');
      setPwSuccess(true);
    } catch (err) {
      if (err instanceof ApiClientError) {
        if (err.status === 401) {
          setPwInvalidField('current');
        } else if (err.status === 400) {
          setPwInvalidField('next');
        }
      }
      setPwError(toUserErrorMessage(err));
    } finally {
      setPwSubmitting(false);
    }
  }

  return (
    <div className="profile-layout">
      <aside className="profile-sidebar" aria-label="Profile navigation">
        <button type="button" className="profile-back-btn" onClick={onBack}>
          ← Back to Shortener
        </button>

        <div className="profile-identity">
          <span className="profile-identity-label">Account</span>
          <span className="profile-identity-email" title={user.email}>
            {user.email}
          </span>
        </div>

        <nav className="profile-nav">
          <button
            type="button"
            className={`profile-nav-item ${section === 'insights' ? 'profile-nav-item--active' : ''}`}
            aria-current={section === 'insights' ? 'page' : undefined}
            onClick={() => setSection('insights')}
          >
            Click Insights
          </button>
          <button
            type="button"
            className={`profile-nav-item ${section === 'api-keys' ? 'profile-nav-item--active' : ''}`}
            aria-current={section === 'api-keys' ? 'page' : undefined}
            onClick={() => setSection('api-keys')}
          >
            Personal API Keys
          </button>
          <button
            type="button"
            className={`profile-nav-item ${section === 'password' ? 'profile-nav-item--active' : ''}`}
            aria-current={section === 'password' ? 'page' : undefined}
            onClick={() => setSection('password')}
          >
            Change Password
          </button>
        </nav>
      </aside>

      <div className="profile-content">
        {section === 'insights' && (
          <section className="panel" aria-labelledby="telemetry-heading">
            <div className="panel-header">
              <h2 id="telemetry-heading" className="panel-title">
                Click Insights
              </h2>
            </div>

            <form className="lookup-form" onSubmit={onLookupSubmit}>
              <input
                aria-label="Short code or URL"
                className={`input ${statsError ? 'input--error' : ''}`}
                aria-invalid={Boolean(statsError)}
                type="text"
                placeholder="Enter code or paste short URL"
                value={lookupInput}
                onChange={(e) => onLookupInputChange(e.target.value)}
              />
              <button
                type="submit"
                className="btn btn-secondary"
                disabled={statsLoading}
              >
                {statsLoading ? 'Loading...' : 'Check'}
              </button>
            </form>

            {statsError && (
              <p className="field-error" role="alert">
                {statsError}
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
                <span className="panel-tag">My Links ({myLinks.length})</span>
                <button
                  type="button"
                  className="btn btn-ghost"
                  disabled={myLinksLoading}
                  onClick={onRefreshLinks}
                >
                  {myLinksLoading ? 'Refreshing...' : 'Refresh'}
                </button>
              </div>

              {myLinksError && (
                <p className="field-error" role="alert">
                  {myLinksError}
                </p>
              )}

              {myLinks.length === 0 && !myLinksLoading ? (
                <div className="empty-state">
                  You have not created any links on this account yet.
                </div>
              ) : (
                <>
                  <ul className="ledger-list">
                    {myLinks.map((item) => (
                      <li
                        key={item.short_code}
                        className={`ledger-item ${
                          stats?.short_code === item.short_code
                            ? 'ledger-item--active'
                            : ''
                        }`}
                      >
                        <div className="ledger-info">
                          <span className="ledger-code">/{item.short_code}</span>
                          <span className="ledger-long" title={item.long_url}>
                            {item.long_url}
                          </span>
                        </div>
                        <div className="ledger-actions">
                          <button
                            type="button"
                            className="btn btn-ghost"
                            onClick={() => onCopy(item.short_url, item.short_code)}
                          >
                            {copiedKey === item.short_code ? 'Copied' : 'Copy'}
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost"
                            onClick={() => onFetchStatsForCode(item.short_code)}
                          >
                            Stats
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost"
                            aria-label={`Delete ${item.short_code}`}
                            onClick={() => onDeleteLink(item.short_code)}
                          >
                            Delete
                          </button>
                        </div>
                      </li>
                    ))}
                  </ul>
                  {myLinksCursor && (
                    <div className="load-more-row">
                      <button
                        type="button"
                        className="btn btn-secondary"
                        disabled={myLinksLoading}
                        onClick={onLoadMoreLinks}
                      >
                        {myLinksLoading ? 'Loading...' : 'Load More'}
                      </button>
                    </div>
                  )}
                </>
              )}
            </div>
          </section>
        )}

        {section === 'api-keys' && (
          <section className="panel" aria-labelledby="api-keys-heading">
            <div className="panel-header">
              <h2 id="api-keys-heading" className="panel-title">
                Personal API Keys
              </h2>
            </div>

            <form className="lookup-form" onSubmit={handleCreateKey} noValidate>
              <input
                aria-label="API key name"
                className={`input ${keyError && !keyName.trim() ? 'input--error' : ''}`}
                type="text"
                placeholder="Key name (e.g. Postman, CLI)"
                value={keyName}
                onChange={(e) => {
                  setKeyName(e.target.value);
                  if (keyError) {
                    setKeyError(null);
                  }
                }}
              />
              <button type="submit" className="btn btn-primary" disabled={keySubmitting}>
                {keySubmitting ? 'Creating...' : 'Create Key'}
              </button>
            </form>

            {keyError && (
              <p className="field-error" role="alert">
                {keyError}
              </p>
            )}

            {createdKey && (
              <div className="result-card api-key-reveal" aria-live="polite">
                <span className="result-label">
                  Copy this key now — it won&apos;t be shown again
                </span>
                <div className="result-url">{createdKey.api_key}</div>
                <div className="result-actions">
                  <button
                    type="button"
                    className="btn btn-primary"
                    onClick={() => onCopy(createdKey.api_key, 'new-api-key')}
                  >
                    {copiedKey === 'new-api-key' ? 'Copied!' : 'Copy API Key'}
                  </button>
                </div>
              </div>
            )}

            <div className="ledger-section">
              <div className="ledger-header">
                <span className="panel-tag">Active Keys ({keys.length})</span>
              </div>

              {keysLoading ? (
                <div className="empty-state">Loading keys...</div>
              ) : keys.length === 0 ? (
                <div className="empty-state">No active API keys yet.</div>
              ) : (
                <ul className="ledger-list">
                  {keys.map((item) => (
                    <li key={item.id} className="ledger-item">
                      <div className="ledger-info">
                        <span className="ledger-code">{item.name}</span>
                        <span className="ledger-long">
                          {item.key_prefix}… · Created {formatTimestamp(item.created_at)}
                          {item.last_used_at
                            ? ` · Last used ${formatTimestamp(item.last_used_at)}`
                            : ''}
                        </span>
                      </div>
                      <div className="ledger-actions">
                        <button
                          type="button"
                          className="btn btn-ghost"
                          onClick={() => void handleRevokeKey(item.id)}
                        >
                          Revoke
                        </button>
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </section>
        )}

        {section === 'password' && (
          <section className="panel" aria-labelledby="password-heading">
            <div className="panel-header">
              <h2 id="password-heading" className="panel-title">
                Change Password
              </h2>
            </div>

            <form className="form-grid password-form" onSubmit={handleChangePassword} noValidate>
              <div className="field">
                <label htmlFor="current-password-input">
                  <span>Current Password</span>
                </label>
                <PasswordInput
                  id="current-password-input"
                  invalid={pwInvalidField === 'current'}
                  autoComplete="current-password"
                  value={currentPassword}
                  onChange={(val) => {
                    setCurrentPassword(val);
                    setPwSuccess(false);
                    if (pwInvalidField === 'current') {
                      setPwInvalidField(null);
                      setPwError(null);
                    }
                  }}
                />
                {pwError && pwInvalidField === 'current' && (
                  <p className="field-error" role="alert">
                    {pwError}
                  </p>
                )}
              </div>

              <div className="field">
                <label htmlFor="new-password-input">
                  <span>New Password</span>
                  <span className="field-hint">min 8 characters</span>
                </label>
                <PasswordInput
                  id="new-password-input"
                  invalid={pwInvalidField === 'next'}
                  autoComplete="new-password"
                  value={newPassword}
                  onChange={(val) => {
                    setNewPassword(val);
                    setPwSuccess(false);
                    if (pwInvalidField === 'next') {
                      setPwInvalidField(null);
                      setPwError(null);
                    }
                  }}
                />
                {pwError && pwInvalidField === 'next' && (
                  <p className="field-error" role="alert">
                    {pwError}
                  </p>
                )}
              </div>

              <div className="field">
                <label htmlFor="confirm-new-password-input">
                  <span>Confirm New Password</span>
                </label>
                <PasswordInput
                  id="confirm-new-password-input"
                  invalid={pwInvalidField === 'confirm'}
                  autoComplete="new-password"
                  value={confirmNewPassword}
                  onChange={(val) => {
                    setConfirmNewPassword(val);
                    setPwSuccess(false);
                    if (pwInvalidField === 'confirm') {
                      setPwInvalidField(null);
                      setPwError(null);
                    }
                  }}
                />
                {pwError && pwInvalidField === 'confirm' && (
                  <p className="field-error" role="alert">
                    {pwError}
                  </p>
                )}
              </div>

              {pwError && pwInvalidField === null && (
                <p className="field-error" role="alert">
                  {pwError}
                </p>
              )}

              {pwSuccess && (
                <p className="field-success" role="status">
                  Password updated successfully.
                </p>
              )}

              <div>
                <button type="submit" className="btn btn-primary" disabled={pwSubmitting}>
                  {pwSubmitting ? 'Updating...' : 'Update Password'}
                </button>
              </div>
            </form>
          </section>
        )}
      </div>
    </div>
  );
}
