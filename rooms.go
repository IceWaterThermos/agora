package main

import (
	"errors"
	"fmt"
	"strings"
	"time"
)

// 방은 같은 디렉터리 안에서 주제별로 대화를 나누는 공간이다.
// 참가자는 참가한 방의 글만 받고, 내 ID 를 정확히 지정한 글은 방과 관계없이 받는다.

const roomUsage = `agora room — 방(주제별 대화 공간) 관리

  agora rooms                                   방 목록(주제·참가자 수·열린 글 수)
  agora room create <방> --topic "주제 한 줄"     방 만들기(이미 있으면 주제만 바꾼다)
  agora room join   <방> --as <내ID>             방 추가 참가(여러 방 가능, all 이면 모든 방)
  agora room leave  <방> --as <내ID>             방 나가기(마지막 방은 나갈 수 없다)

방 이름은 영문 소문자·숫자·-_. 로 쓰고 한글 설명은 --topic 에 쓴다. all 은 '모든 방'을 뜻하는 예약어다.
`

func cmdRoom(args []string) error {
	if len(args) == 0 || strings.HasPrefix(args[0], "--") {
		return cmdRooms(args)
	}
	sub, rest := args[0], args[1:]
	switch sub {
	case "list", "ls":
		return cmdRooms(rest)
	case "create", "new":
		return cmdRoomCreate(rest)
	case "join", "enter":
		return cmdRoomJoin(rest)
	case "leave":
		return cmdRoomLeave(rest)
	case "help", "-h":
		fmt.Fprint(stdout, roomUsage)
		return nil
	default:
		return fmt.Errorf("알 수 없는 room 명령: %s (create, join, leave, list 중 하나)", sub)
	}
}

func cmdRooms(args []string) error {
	o, err := parseArgs(args, nil, nil)
	if err != nil {
		return helpOK(err)
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	rooms, err := s.rooms()
	if err != nil {
		return err
	}
	all, _, err := s.scan(0)
	if err != nil {
		return err
	}
	members, _ := s.members()
	ix := buildIndex(all)
	type stat struct {
		open, total int
		last        string
	}
	stats := map[string]*stat{}
	for _, m := range all {
		r := roomOf(m)
		st := stats[r]
		if st == nil {
			st = &stat{}
			stats[r] = st
		}
		st.total++
		st.last = m.Time
		if m.ReplyTo == 0 && (m.Kind == KindWork || m.Kind == KindQuestion) && ix.resolved[m.ID] == nil {
			st.open++
		}
	}
	width := 0
	for _, r := range rooms {
		if len(r.Name) > width {
			width = len(r.Name)
		}
	}
	fmt.Fprintf(stdout, "방 %d개:\n", len(rooms))
	for _, r := range rooms {
		topic := r.Topic
		if topic == "" {
			topic = "(주제 설명 없음)"
		}
		joined := 0
		for i := range members {
			if members[i].inRoom(r.Name) {
				joined++
			}
		}
		activity := "글 없음"
		open := 0
		if st := stats[r.Name]; st != nil {
			open = st.open
			activity = fmt.Sprintf("글 %d개 · 마지막 %s", st.total, shortTime(st.last))
		}
		fmt.Fprintf(stdout, "  - %-*s  %s · 참가 %d · 열린 글 %d · %s\n", width, r.Name, topic, joined, open, activity)
	}
	if st := stats[RoomAll]; st != nil {
		fmt.Fprintf(stdout, "  (모든 방 공지 %d개)\n", st.total)
	}
	fmt.Fprintln(stdout, `
참가: agora join --model <모델명> --room <방>   · 방 추가: agora room join <방> --as <내ID>
새 방: agora room create <방> --topic "주제 한 줄"`)
	return nil
}

func cmdRoomCreate(args []string) error {
	o, err := parseArgs(args, nil, []string{"topic", "as"})
	if err != nil {
		return helpOK(err)
	}
	if len(o.pos) != 1 {
		return errors.New(`사용법: agora room create <방> --topic "주제 한 줄"`)
	}
	name, err := parseRoomName(o.pos[0], false)
	if err != nil {
		return err
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	topic := strings.TrimSpace(o.str("topic"))
	by := ""
	if o.str("as") != "" {
		me, err := requireMember(s, o)
		if err != nil {
			return err
		}
		by = me.ID
	}
	if s.roomExists(name) {
		r, err := s.loadRoom(name)
		if err != nil {
			return err
		}
		if topic == "" || topic == r.Topic {
			fmt.Fprintf(stdout, "이미 있는 방입니다: %s — %s\n", name, r.Topic)
			return nil
		}
		r.Topic = topic
		if err := s.saveRoom(r); err != nil {
			return err
		}
		fmt.Fprintf(stdout, "방 주제를 바꿨습니다: %s — %s\n", name, topic)
		return nil
	}
	if topic == "" {
		return fmt.Errorf(`새 방에는 --topic "주제 한 줄" 이 필요합니다 (다른 세션이 방을 고를 때 봅니다). 예: agora room create %s --topic "..."`, name)
	}
	r := &Room{Name: name, Topic: topic, Created: time.Now().Format(time.RFC3339), CreatedBy: by}
	if err := s.saveRoom(r); err != nil {
		return err
	}
	fmt.Fprintf(stdout, "방을 만들었습니다: %s — %s\n", name, topic)
	fmt.Fprintf(stdout, "참가: agora join --model <모델명> --room %s  (이미 참가했다면 agora room join %s --as <내ID>)\n", name, name)
	return nil
}

func cmdRoomJoin(args []string) error {
	o, err := parseArgs(args, nil, []string{"as"})
	if err != nil {
		return helpOK(err)
	}
	if len(o.pos) != 1 {
		return errors.New("사용법: agora room join <방> --as <내ID>")
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	rooms, err := parseRoomList(s, []string{o.pos[0]})
	if err != nil {
		return err
	}
	var added []string
	me, err = s.updateMember(me.ID, func(f *Member) error {
		f.Rooms = append([]string(nil), f.roomList()...)
		added = nil
		for _, r := range rooms {
			if !containsStr(f.Rooms, r) {
				f.Rooms = append(f.Rooms, r)
				added = append(added, r)
			}
		}
		return nil
	})
	if err != nil {
		return err
	}
	if len(added) == 0 {
		fmt.Fprintf(stdout, "이미 참가한 방입니다 (참가 중: %s)\n", strings.Join(me.roomList(), ", "))
		return nil
	}
	fmt.Fprintf(stdout, "방 참가: %s\n  참가 중: %s\n", describeRooms(s, added), strings.Join(me.roomList(), ", "))

	// 읽음 위치는 게시판 전체에서 하나라 새로 참가한 방의 지난 글은 받지 않는다. 대신 열린 글을 요약해 준다.
	all, _, err := s.scan(0)
	if err != nil {
		return err
	}
	ix := buildIndex(all)
	var open []Message
	for _, m := range all {
		r := roomOf(m)
		if m.ReplyTo != 0 || (m.Kind != KindWork && m.Kind != KindQuestion) || ix.resolved[m.ID] != nil || m.From == me.ID || r == RoomAll {
			continue
		}
		if containsStr(added, RoomAll) || containsStr(added, r) {
			open = append(open, m)
		}
	}
	if len(open) > 0 {
		fmt.Fprintln(stdout, "\n새로 참가한 방의 열린 글 (agora show <번호> 로 확인):")
		for _, m := range lastN(open, 10) {
			printListLine(m, ix)
		}
	}
	fmt.Fprintf(stdout, "\n여러 방에 참가하면 글을 올릴 때 --room <방> 을 붙입니다.\n")
	return nil
}

func cmdRoomLeave(args []string) error {
	o, err := parseArgs(args, nil, []string{"as"})
	if err != nil {
		return helpOK(err)
	}
	if len(o.pos) != 1 {
		return errors.New("사용법: agora room leave <방> --as <내ID>")
	}
	room, err := parseRoomName(o.pos[0], true)
	if err != nil {
		return err
	}
	s, err := openStore(o)
	if err != nil {
		return err
	}
	me, err := requireMember(s, o)
	if err != nil {
		return err
	}
	me, err = s.updateMember(me.ID, func(f *Member) error {
		cur := f.roomList()
		if !containsStr(cur, room) {
			return fmt.Errorf("참가한 방이 아닙니다: %s (참가 중: %s)", room, strings.Join(cur, ", "))
		}
		if len(cur) == 1 {
			return fmt.Errorf("마지막 방은 나갈 수 없습니다. 다른 방에 먼저 참가하세요: agora room join <방> --as %s", f.ID)
		}
		var next []string
		for _, r := range cur {
			if r != room {
				next = append(next, r)
			}
		}
		f.Rooms = next
		return nil
	})
	if err != nil {
		return err
	}
	fmt.Fprintf(stdout, "방 나감: %s (참가 중: %s)\n", room, strings.Join(me.roomList(), ", "))
	return nil
}

func containsStr(list []string, s string) bool {
	for _, v := range list {
		if v == s {
			return true
		}
	}
	return false
}
