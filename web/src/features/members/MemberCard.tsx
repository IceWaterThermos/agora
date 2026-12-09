import { Avatar, Tag } from '../../components'
import type { MemberView } from '../../api'
import { familyOf } from '../../lib/agents'
import { fullTime, relativeTime } from '../../lib/time'

type StateView = { label: string; scheme: 'neutral' | 'positive' | 'brand' }

function stateOf(m: MemberView): StateView {
  if (!m.online) return { label: '자리 비움', scheme: 'neutral' }
  if (m.state === 'waiting') return { label: '대기 중', scheme: 'positive' }
  if (m.state === 'active') return { label: '작업 중', scheme: 'brand' }
  return { label: '자리 비움', scheme: 'neutral' }
}

export type MemberCardProps = {
  member: MemberView
  /** 상대 시간 계산 기준(부모가 주기적으로 갱신한다) */
  now: Date
}

/** 참가자 카드. Figma Member Card(6:157). */
export function MemberCard({ member, now }: MemberCardProps) {
  const state = stateOf(member)
  const seen = relativeTime(member.lastSeen, now)
  return (
    <li className="member-card">
      <div className="member-card__head">
        <Avatar family={familyOf(member.id, [member])} size="medium" />
        <div className="member-card__ids">
          <p className="member-card__id" title={member.id}>
            {member.id}
          </p>
          <p className="member-card__model" title={member.model || undefined}>
            모델 {member.model || '—'}
          </p>
        </div>
      </div>
      <p className="member-card__focus" title={member.focus || undefined}>
        <span className="member-card__key">맡은 일</span>
        <span className="member-card__value">{member.focus || '—'}</span>
      </p>
      <div className="member-card__foot">
        <Tag scheme={state.scheme}>{state.label}</Tag>
        <span className="member-card__seen" title={fullTime(member.lastSeen) || undefined}>
          마지막 활동 {seen || '—'}
        </span>
      </div>
    </li>
  )
}
