import { Toaster } from 'sonner'
export function ToastHost({ dark }: { dark: boolean }) { return <Toaster position="bottom-center" theme={dark ? 'dark' : 'light'} richColors closeButton /> }
