package resolver

// Diagnostic messages: the default message patterns of FirErrorsDefaultMessages /
// FirJvmErrorsDefaultMessages (generated messageTable) and java.text.MessageFormat formatting
// of rendered arguments. Port of crates/kestrel_resolve/src/checkers/messages.rs (the message part
// of KtDiagnosticRenderers / AbstractKtDiagnosticWithParametersRenderer of kotlinc 2.4.21,
// Kotlin project, Apache License 2.0).

import (
	"fmt"
	"sort"
	"strconv"
	"strings"
)

type messageEntry struct {
	factory   string
	pattern   string
	renderers []string
}

// syntaxMessages is FirSyntaxErrorsDefaultMessages (raw FIR building; not part of the table).
var syntaxMessages = []messageEntry{{"SYNTAX", "Syntax error{0}.", []string{"OPTIONAL_COLON_TO_STRING"}}}

func messageEntryOf(factory string) *messageEntry {
	i := sort.Search(len(messageTable), func(i int) bool { return messageTable[i].factory >= factory })
	if i < len(messageTable) && messageTable[i].factory == factory {
		return &messageTable[i]
	}
	for i := range syntaxMessages {
		if syntaxMessages[i].factory == factory {
			return &syntaxMessages[i]
		}
	}
	return nil
}

// MessagePattern is the default message pattern of a factory (false: not registered by the
// released compiler).
func MessagePattern(factory string) (string, bool) {
	if e := messageEntryOf(factory); e != nil {
		return e.pattern, true
	}
	return "", false
}

// MessageRenderers are the names of the parameter renderers of a factory, in parameter order.
func MessageRenderers(factory string) ([]string, bool) {
	if e := messageEntryOf(factory); e != nil {
		return e.renderers, true
	}
	return nil, false
}

// RenderMessage is the rendered message of a diagnostic: MessageFormat.format(pattern,
// renderedArguments), or the pattern itself for factories without parameters.
func RenderMessage(factory string, args []string) (string, bool) {
	e := messageEntryOf(factory)
	if e == nil {
		return "", false
	}
	if len(e.renderers) == 0 {
		return e.pattern, true
	}
	return FormatMessage(e.pattern, args), true
}

// RenderMessageOrRaw is the CLI text of a diagnostic: its message, or FACTORY: args for a
// factory without a message in the released compiler.
func RenderMessageOrRaw(factory string, args []string) string {
	if m, ok := RenderMessage(factory, args); ok {
		return m
	}
	if len(args) == 0 {
		return factory
	}
	return factory + ": " + strings.Join(args, ", ")
}

// FormatMessage is MessageFormat.format(pattern, args) for the syntax the default messages use:
// {n} arguments, {n,choice,...} over an integer argument (with {n,number,integer} inside), ”
// for a quote and '...' quoted literal text.
func FormatMessage(pattern string, args []string) string {
	var out strings.Builder
	rs := []rune(pattern)
	quoted := false
	for i := 0; i < len(rs); i++ {
		c := rs[i]
		switch {
		case c == '\'':
			if i+1 < len(rs) && rs[i+1] == '\'' {
				i++
				out.WriteRune('\'')
			} else {
				quoted = !quoted
			}
		case c == '{' && !quoted:
			// The element up to its matching brace (choice formats nest braces).
			var element strings.Builder
			depth := 0
			for i++; i < len(rs); i++ {
				d := rs[i]
				if d == '{' {
					depth++
				} else if d == '}' {
					if depth == 0 {
						break
					}
					depth--
				}
				element.WriteRune(d)
			}
			formatElement(element.String(), args, pattern, &out)
		default:
			out.WriteRune(c)
		}
	}
	return out.String()
}

func formatElement(element string, args []string, pattern string, out *strings.Builder) {
	parts := strings.SplitN(element, ",", 3)
	n, err := strconv.Atoi(strings.TrimSpace(parts[0]))
	if err != nil {
		panic(fmt.Sprintf("resolver: unsupported MessageFormat element {%s} in %q", element, pattern))
	}
	if n >= len(args) {
		// MessageFormat keeps elements without an argument as they are.
		out.WriteString("{" + element + "}")
		return
	}
	arg := args[n]
	switch {
	case len(parts) == 1:
		out.WriteString(arg)
	case len(parts) == 3 && strings.TrimSpace(parts[1]) == "number" && strings.TrimSpace(parts[2]) == "integer":
		out.WriteString(arg)
	case len(parts) == 3 && strings.TrimSpace(parts[1]) == "choice":
		value, err := strconv.ParseFloat(arg, 64)
		if err != nil {
			panic(fmt.Sprintf("resolver: choice argument %q of %q is not a number", arg, pattern))
		}
		out.WriteString(FormatMessage(chooseMessage(parts[2], value, pattern), args))
	default:
		panic(fmt.Sprintf("resolver: unsupported MessageFormat element {%s} in %q", element, pattern))
	}
}

// chooseMessage is ChoiceFormat.format: the last choice whose limit is at most the value (#) or
// below it (<), else the first one.
func chooseMessage(choices string, value float64, pattern string) string {
	chosen, has := "", false
	for _, choice := range strings.Split(choices, "|") {
		at := strings.IndexAny(choice, "#<")
		if at < 0 {
			panic(fmt.Sprintf("resolver: malformed choice %q in %q", choice, pattern))
		}
		limit, err := strconv.ParseFloat(strings.TrimSpace(choice[:at]), 64)
		if err != nil {
			panic(fmt.Sprintf("resolver: malformed choice limit %q in %q", choice, pattern))
		}
		applies := value > limit
		if choice[at] == '#' {
			applies = value >= limit
		}
		if applies || !has {
			chosen, has = choice[at+1:], true
		}
		if !applies {
			break
		}
	}
	return chosen
}
