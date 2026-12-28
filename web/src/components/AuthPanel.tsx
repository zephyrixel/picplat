import { KeyIcon } from '@phosphor-icons/react/Key'
import { PlusIcon } from '@phosphor-icons/react/Plus'
import { ShieldCheckIcon } from '@phosphor-icons/react/ShieldCheck'
import { SignInIcon } from '@phosphor-icons/react/SignIn'
import { SignOutIcon } from '@phosphor-icons/react/SignOut'
import { TrashIcon } from '@phosphor-icons/react/Trash'
import { XIcon } from '@phosphor-icons/react/X'
import { useTranslation } from 'react-i18next'
import { notify } from './Toast'
import { useEffect, useState } from 'react'
import { authMe, createToken, listTokens, login, logout, revokeToken, type AuthInfo, type TokenInfo } from '../api'
import { formatBytes, formatDate } from '../utils'

type Props = { onAuthChange: (authenticated: boolean) => void }

export function AuthPanel({ onAuthChange }: Props) {
  const { t } = useTranslation()
  const [info, setInfo] = useState<AuthInfo | null>(null)
  const [loginOpen, setLoginOpen] = useState(false)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [tokens, setTokens] = useState<TokenInfo[]>([])
  const [tokenName, setTokenName] = useState('')
  const [newToken, setNewToken] = useState('')
  const [tokenOpen, setTokenOpen] = useState(false)
  const update = (value: AuthInfo) => {
    setInfo(value)
    onAuthChange(value.authenticated)
  }

  useEffect(() => {
    void authMe()
      .then(update)
      .catch(() => undefined)
  }, [])
  useEffect(() => {
    if (info?.authenticated)
      void listTokens()
        .then(setTokens)
        .catch(() => setTokens([]))
    else setTokens([])
  }, [info?.authenticated])

  const submitLogin = async (event: React.FormEvent) => {
    event.preventDefault()
    try {
      update(await login(username, password))
      setPassword('')
      setLoginOpen(false)
      notify.success('auth.signedIn')
    } catch (error) {
      notify.requestError(error)
    }
  }
  const signOut = async () => {
    try {
      update(await logout())
      setTokenOpen(false)
      setNewToken('')
      setTokenName('')
      notify.success('auth.signedOut')
    } catch (error) {
      notify.requestError(error)
    }
  }
  const addToken = async () => {
    try {
      const result = await createToken(tokenName)
      setTokenName('')
      setNewToken(result.token)
      setTokenOpen(true)
      setTokens(await listTokens())
      notify.success('auth.created')
    } catch (error) {
      notify.requestError(error)
    }
  }
  const removeToken = async (id: number) => {
    try {
      await revokeToken(id)
      setTokens(await listTokens())
      notify.success('auth.revoked')
    } catch (error) {
      notify.requestError(error)
    }
  }

  if (!info?.auth_enabled) return null
  if (!info.authenticated)
    return (
      <>
        <button className="auth-button" aria-expanded={loginOpen} onClick={() => setLoginOpen(true)}>
          <SignInIcon size={18} />
          {t('auth.signIn')}
        </button>
        {loginOpen && (
          <div className="auth-popover">
            <button className="icon-btn auth-close" onClick={() => setLoginOpen(false)} aria-label={t('app.close')}>
              <XIcon size={16} />
            </button>
            <form onSubmit={submitLogin}>
              <strong>{t('auth.login')}</strong>
              <input
                value={username}
                onChange={(event) => setUsername(event.target.value)}
                aria-label={t('auth.username')}
                placeholder={t('auth.username')}
                autoComplete="username"
                required
              />
              <input
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                aria-label={t('auth.password')}
                placeholder={t('auth.password')}
                type="password"
                autoComplete="current-password"
                required
              />
              <button className="small-btn" type="submit">
                <SignInIcon size={16} />
                {t('auth.signIn')}
              </button>
            </form>
          </div>
        )}
      </>
    )
  return (
    <div className="auth-area">
      <button className="auth-button" aria-expanded={tokenOpen} onClick={() => setTokenOpen((value) => !value)}>
        <KeyIcon size={18} />
        <span className="username">{info.username}</span>
        <span className="auth-quota">
          {info.used_files ?? 0}/{info.quota_files || '∞'}
        </span>
      </button>
      <button className="icon-btn" onClick={signOut} aria-label={t('auth.signOut')}>
        <SignOutIcon size={16} />
      </button>
      {tokenOpen && (
        <div className="auth-popover token-popover">
          <div className="token-heading">
            <strong>
              <ShieldCheckIcon size={18} />
              {t('auth.tokens')}
            </strong>
            <button className="icon-btn" onClick={() => setTokenOpen(false)} aria-label={t('app.close')}>
              <XIcon size={16} />
            </button>
          </div>
          {newToken && (
            <div className="new-token">
              <small>{t('auth.once')}</small>
              <code>{newToken}</code>
              <button className="icon-btn" onClick={() => setNewToken('')} aria-label={t('auth.hide')}>
                <XIcon size={16} />
              </button>
            </div>
          )}
          <div className="token-create">
            <input
              value={tokenName}
              onChange={(event) => setTokenName(event.target.value)}
              aria-label={t('auth.name')}
              placeholder={t('auth.name')}
            />
            <button className="small-btn" onClick={addToken} disabled={!tokenName.trim()}>
              <PlusIcon size={16} />
              {t('auth.create')}
            </button>
          </div>
          {tokens.map((item) => (
            <div className="token-row" key={item.id}>
              <div>
                <strong>{item.name}</strong>
                <small>{formatDate(item.created_at)}</small>
              </div>
              <button
                className="icon-btn"
                onClick={() => removeToken(item.id)}
                aria-label={t('auth.revoke', { name: item.name })}
              >
                <TrashIcon size={18} />
              </button>
            </div>
          ))}
          <small className="quota-note">
            {t('auth.storage', {
              used: formatBytes(info.used_bytes ?? 0),
              limit: info.quota_bytes ? formatBytes(info.quota_bytes) : t('auth.unlimited'),
            })}
          </small>
        </div>
      )}
    </div>
  )
}
