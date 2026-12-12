import { useTranslation } from 'react-i18next'
import type { AssistantMode, Preferences } from '../lib/api'
import { Segmented } from './ui'

const MODES: AssistantMode[] = ['off', 'suggest', 'auto']

/** Asistente con Jev (TypeSafe AI). Solo aparece si el servidor lo tiene configurado. */
export function AssistantPrefs({ value, onChange }: { value: Preferences; onChange: (c: Partial<Preferences>) => void }) {
  const { t } = useTranslation()
  return (
    <section className="flex flex-col gap-3 border-t border-line pt-6">
      <h2 className="text-lg font-bold">{t('assistant.title')}</h2>
      <p className="text-muted">{t('assistant.intro')}</p>
      <Segmented label={t('assistant.mode')} hint={t(`assistant.modeHint.${value.assistant}`)} value={value.assistant}
        onChange={(v) => onChange({ assistant: v as AssistantMode })}
        options={MODES.map((m) => ({ value: m, label: t(`assistant.modes.${m}`) }))} />
      <p className="hint">{t('assistant.privacy')}</p>
    </section>
  )
}
