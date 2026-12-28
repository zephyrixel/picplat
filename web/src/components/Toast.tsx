import { CheckCircleIcon } from '@phosphor-icons/react/CheckCircle'
import { WarningCircleIcon } from '@phosphor-icons/react/WarningCircle'
import { XIcon } from '@phosphor-icons/react/X'
import type { ParseKeys } from 'i18next'
import { useTranslation } from 'react-i18next'
import { toast, Toaster } from 'sonner'
import { errorCode } from '../lib/apiError'

type Values = { count?: number; name?: string; label?: ParseKeys }

// Keep the message translatable for as long as the toast is visible.
function Message({ id, values }: { id: ParseKeys; values?: Values }) {
  const { t } = useTranslation()
  return t(id, { ...values, label: values?.label && t(values.label) })
}

export const notify = {
  success: (id: ParseKeys, values?: Values) => toast.success(<Message id={id} values={values} />),
  error: (id: ParseKeys, values?: Values) => toast.error(<Message id={id} values={values} />),
  requestError: (error: unknown) => toast.error(<Message id={`errors.${errorCode(error)}`} />),
}

export function ToastHost({ dark }: { dark: boolean }) {
  const { t } = useTranslation()
  return (
    <Toaster
      position="bottom-center"
      theme={dark ? 'dark' : 'light'}
      icons={{
        success: <CheckCircleIcon size={20} weight="fill" />,
        error: <WarningCircleIcon size={20} weight="fill" />,
        close: <XIcon size={14} weight="bold" />,
      }}
      closeButton
      containerAriaLabel={t('app.notifications')}
      toastOptions={{ closeButtonAriaLabel: t('app.close') }}
    />
  )
}
