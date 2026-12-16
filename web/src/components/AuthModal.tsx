import { FormEvent, useEffect, useState } from 'react';
import {
  ApiClientError,
  loginUser,
  registerUser,
  type UserResponse,
} from '../api/client';
import { toUserErrorMessage } from '../lib/errors';
import { PasswordInput } from './PasswordInput';

type AuthMode = 'login' | 'register';
type AuthField = 'email' | 'password' | 'confirmPassword' | null;

interface AuthModalProps {
  isOpen: boolean;
  onClose: () => void;
  onAuthenticated: (user: UserResponse) => void;
}

export function AuthModal({ isOpen, onClose, onAuthenticated }: AuthModalProps) {
  const [mode, setMode] = useState<AuthMode>('login');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [submitting, setSubmitting] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [invalidField, setInvalidField] = useState<AuthField>(null);

  useEffect(() => {
    if (!isOpen) {
      return;
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        onClose();
      }
    };
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [isOpen, onClose]);

  if (!isOpen) {
    return null;
  }

  function switchMode(next: AuthMode) {
    setMode(next);
    setConfirmPassword('');
    setErrorMessage(null);
    setInvalidField(null);
  }

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    setErrorMessage(null);
    setInvalidField(null);

    const trimmedEmail = email.trim();
    if (!trimmedEmail || !trimmedEmail.includes('@')) {
      setInvalidField('email');
      setErrorMessage('Please enter a valid email address.');
      return;
    }

    if (mode === 'register' && password.length < 8) {
      setInvalidField('password');
      setErrorMessage('Password must be at least 8 characters long.');
      return;
    }

    if (mode === 'register' && password !== confirmPassword) {
      setInvalidField('confirmPassword');
      setErrorMessage('Passwords do not match.');
      return;
    }

    if (!password) {
      setInvalidField('password');
      setErrorMessage('Please enter your password.');
      return;
    }

    setSubmitting(true);
    try {
      const user =
        mode === 'register'
          ? await registerUser({ email: trimmedEmail, password })
          : await loginUser({ email: trimmedEmail, password });
      setEmail('');
      setPassword('');
      setConfirmPassword('');
      onAuthenticated(user);
      onClose();
    } catch (err) {
      if (err instanceof ApiClientError) {
        if (err.message === 'invalid email address' || err.status === 409) {
          setInvalidField('email');
        } else if (err.message.startsWith('password must be')) {
          setInvalidField('password');
        }
      }
      setErrorMessage(toUserErrorMessage(err));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onClick={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        className="modal-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby="auth-modal-title"
      >
        <div className="modal-header">
          <h2 id="auth-modal-title" className="panel-title">
            {mode === 'login' ? 'Sign In' : 'Create Account'}
          </h2>
          <button
            type="button"
            className="btn btn-ghost"
            aria-label="Close modal"
            onClick={onClose}
          >
            ×
          </button>
        </div>

        <div className="mode-tabs modal-tabs" role="tablist" aria-label="Account action">
          <button
            type="button"
            role="tab"
            aria-selected={mode === 'login'}
            className={`mode-tab ${mode === 'login' ? 'mode-tab--active' : ''}`}
            onClick={() => switchMode('login')}
          >
            Sign In
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === 'register'}
            className={`mode-tab ${mode === 'register' ? 'mode-tab--active' : ''}`}
            onClick={() => switchMode('register')}
          >
            Create Account
          </button>
        </div>

        <form className="form-grid" onSubmit={handleSubmit} noValidate>
          <div className="field">
            <label htmlFor="auth-email-input">
              <span>Email</span>
            </label>
            <input
              id="auth-email-input"
              className={`input ${invalidField === 'email' ? 'input--error' : ''}`}
              aria-invalid={invalidField === 'email'}
              type="email"
              autoComplete="email"
              placeholder="you@example.com"
              value={email}
              onChange={(e) => {
                setEmail(e.target.value);
                if (invalidField === 'email') {
                  setInvalidField(null);
                  setErrorMessage(null);
                }
              }}
            />
            {errorMessage && invalidField === 'email' && (
              <p className="field-error" role="alert">
                {errorMessage}
              </p>
            )}
          </div>

          <div className="field">
            <label htmlFor="auth-password-input">
              <span>Password</span>
              {mode === 'register' && <span className="field-hint">min 8 characters</span>}
            </label>
            <PasswordInput
              id="auth-password-input"
              invalid={invalidField === 'password'}
              autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
              value={password}
              onChange={(val) => {
                setPassword(val);
                if (invalidField === 'password') {
                  setInvalidField(null);
                  setErrorMessage(null);
                }
              }}
            />
            {errorMessage && invalidField === 'password' && (
              <p className="field-error" role="alert">
                {errorMessage}
              </p>
            )}
          </div>

          {mode === 'register' && (
            <div className="field">
              <label htmlFor="auth-confirm-password-input">
                <span>Confirm Password</span>
              </label>
              <PasswordInput
                id="auth-confirm-password-input"
                invalid={invalidField === 'confirmPassword'}
                autoComplete="new-password"
                value={confirmPassword}
                onChange={(val) => {
                  setConfirmPassword(val);
                  if (invalidField === 'confirmPassword') {
                    setInvalidField(null);
                    setErrorMessage(null);
                  }
                }}
              />
              {errorMessage && invalidField === 'confirmPassword' && (
                <p className="field-error" role="alert">
                  {errorMessage}
                </p>
              )}
            </div>
          )}

          {errorMessage && invalidField === null && (
            <p className="field-error" role="alert">
              {errorMessage}
            </p>
          )}

          <button type="submit" className="btn btn-primary modal-submit" disabled={submitting}>
            {submitting
              ? mode === 'login'
                ? 'Signing in...'
                : 'Creating account...'
              : mode === 'login'
                ? 'Sign In'
                : 'Create Account'}
          </button>
        </form>
      </div>
    </div>
  );
}
