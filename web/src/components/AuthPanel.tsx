import { KeyRound, LogIn, LogOut, Plus, ShieldCheck, Trash2, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { authMe, createToken, listTokens, login, logout, revokeToken, type AuthInfo, type TokenInfo } from '../api'
import { formatBytes, formatDate } from '../utils'

type Props = { onAuthChange: (info: AuthInfo) => void; notify: (message: string, kind?: 'error'|'ok') => void }

export function AuthPanel({ onAuthChange, notify }: Props) {
  const [info, setInfo] = useState<AuthInfo | null>(null)
  const [loginOpen, setLoginOpen] = useState(false)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [tokens, setTokens] = useState<TokenInfo[]>([])
  const [tokenName, setTokenName] = useState('')
  const [newToken, setNewToken] = useState('')
  const [tokenOpen, setTokenOpen] = useState(false)
  const update = (value: AuthInfo) => { setInfo(value); onAuthChange(value) }

  useEffect(() => { void authMe().then(update).catch(() => undefined) }, [])
  useEffect(() => { if (info?.authenticated) void listTokens().then(setTokens).catch(() => setTokens([])); else setTokens([]) }, [info?.authenticated])

  const submitLogin = async (event: React.FormEvent) => {
    event.preventDefault()
    try { update(await login(username, password)); setPassword(''); setLoginOpen(false); notify('登录成功') } catch (error) { notify((error as Error).message, 'error') }
  }
  const signOut = async () => { try { update(await logout()); notify('已退出登录') } catch (error) { notify((error as Error).message, 'error') } }
  const addToken = async () => {
    try { const result = await createToken(tokenName); setTokenName(''); setNewToken(result.token); setTokenOpen(true); setTokens(await listTokens()); notify('Token 已创建，请立即保存') } catch (error) { notify((error as Error).message, 'error') }
  }
  const removeToken = async (id: number) => {
    try { await revokeToken(id); setTokens(await listTokens()); notify('Token 已吊销') } catch (error) { notify((error as Error).message, 'error') }
  }

  if (!info?.auth_enabled) return null
  if (!info.authenticated) return <><button className="auth-button" onClick={() => setLoginOpen(true)}><LogIn size={15}/>登录</button>{loginOpen && <div className="auth-popover"><button className="icon-btn auth-close" onClick={() => setLoginOpen(false)} aria-label="关闭"><X size={16}/></button><form onSubmit={submitLogin}><strong>账户登录</strong><input value={username} onChange={event => setUsername(event.target.value)} placeholder="用户名" autoComplete="username" required/><input value={password} onChange={event => setPassword(event.target.value)} placeholder="密码" type="password" autoComplete="current-password" required/><button className="small-btn" type="submit"><LogIn size={14}/>登录</button></form></div>}</>
  return <div className="auth-area"><button className="auth-button" onClick={() => setTokenOpen(value => !value)}><KeyRound size={15}/>{info.username}<span className="auth-quota">{info.used_files ?? 0}/{info.quota_files || '∞'}</span></button><button className="icon-btn" onClick={signOut} aria-label="退出登录"><LogOut size={16}/></button>{tokenOpen && <div className="auth-popover token-popover"><div className="token-heading"><strong><ShieldCheck size={15}/>API Token</strong><button className="icon-btn" onClick={() => setTokenOpen(false)} aria-label="关闭"><X size={16}/></button></div>{newToken && <div className="new-token"><small>仅显示一次，请复制保存</small><code>{newToken}</code><button className="icon-btn" onClick={() => setNewToken('')} aria-label="隐藏 Token"><X size={14}/></button></div>}<div className="token-create"><input value={tokenName} onChange={event => setTokenName(event.target.value)} placeholder="Token 名称"/><button className="small-btn" onClick={addToken} disabled={!tokenName.trim()}><Plus size={14}/>创建</button></div>{tokens.map(item => <div className="token-row" key={item.id}><div><strong>{item.name}</strong><small>{formatDate(item.created_at)}</small></div><button className="icon-btn" onClick={() => removeToken(item.id)} aria-label={`吊销 ${item.name}`}><Trash2 size={15}/></button></div>)}<small className="quota-note">容量 {formatBytes(info.used_bytes ?? 0)} / {info.quota_bytes ? formatBytes(info.quota_bytes) : '不限'}</small></div>}</div>
}

