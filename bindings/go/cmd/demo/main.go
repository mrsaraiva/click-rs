//go:build cgo

package main

import (
	"fmt"
	"os"

	click "github.com/mrsaraiva/click-rs/bindings/go"
)

func must(err error) {
	if err != nil {
		panic(err)
	}
}

func main() {
	adapter, err := click.NewCallbackAdapter(func(context *click.CallbackContext) (click.CallbackResult, error) {
		if err := context.WriteStdout("hello from Go\n"); err != nil {
			return click.CallbackResult{}, err
		}
		if err := context.WriteStderr("ordered diagnostic\n"); err != nil {
			return click.CallbackResult{}, err
		}
		return click.Return(click.String("go-result")), nil
	})
	must(err)
	defer adapter.Close()

	leaf, err := click.NewCommandBuilder("greet")
	must(err)
	defer leaf.Close()
	addHelp := true
	must(leaf.Configure(click.CommandConfig{
		Help:          click.SomeText("Emit a greeting."),
		ShortHelp:     click.SomeText("Greet somebody."),
		AddHelpOption: &addHelp,
	}))
	must(leaf.AddBoolOption(click.BoolOption{Name: "--shout", Help: "Uppercase output."}))
	must(leaf.AddStringArgument(click.StringArgument{Name: "name", Help: "Name to greet.", Required: true}))
	must(leaf.SetCallback(adapter))
	command, err := leaf.Finish()
	must(err)
	defer command.Close()

	nested, err := click.NewGroupBuilder("tools")
	must(err)
	defer nested.Close()
	must(nested.Configure(click.GroupConfig{Help: click.SomeText("Nested tools.")}))
	must(nested.AddCommandRegistration(command, click.CommandRegistration{
		Name: "greet", Aliases: []string{"hi"},
	}))
	nestedCommand, err := nested.Finish()
	must(err)
	defer nestedCommand.Close()

	root, err := click.NewGroupBuilder("app")
	must(err)
	defer root.Close()
	must(root.SetHelp("Canonical Go Click application."))
	must(root.AddCommand(nestedCommand))
	graph, err := root.Finish()
	must(err)
	defer graph.Close()

	input := click.NewInvocation("app", "tools", "hi", "--shout", "Ada")
	input.Environment = []click.EnvironmentEntry{{Key: "CLICK_CANONICAL", Value: "explicit"}}
	input.LogicalCWD = "/workspace"
	result, err := graph.Invoke(input)
	must(err)
	defer result.Close()
	if err := result.CallbackError(); err != nil {
		panic(err)
	}
	events, err := result.EventCount()
	must(err)
	for index := uint64(0); index < events; index++ {
		event, err := result.Event(index)
		must(err)
		output := os.Stdout
		if event.Stream == click.Stderr {
			output = os.Stderr
		}
		if _, err := output.Write(event.Bytes); err != nil {
			panic(err)
		}
	}
	value, err := result.Value()
	must(err)
	defer value.Close()
	text, err := value.String()
	must(err)
	fmt.Fprintf(os.Stdout, "result=%s\n", text)
}
