# Workflows

Muse can do a task in two ways:

- **AI:** you describe the result and Muse works out the steps.
- **Workflow:** the steps are saved. They run the same way every time, and Muse is asked only where a step says so.

Pick one beside the box on **Now**. With **Workflow**, say what you want in your own words ("check pull request 14 in owner/repo"). The matching workflow opens with its inputs filled in, and nothing runs until you press **Run**. Muse can also find, run and change workflows from a chat.

## Make one

- **Show it once.** Give an address and do the task yourself. Each click and each field becomes a step, and what you typed becomes an input. While recording you can keep selected text, stop for your yes, or let Muse decide.
- **Say it.** Muse writes the steps. You read them before anything is saved.
- **Build it** step by step in the editor.

Passwords are never recorded. A sign-in becomes a step that hands the page to you.

## The steps

| Step | What it does |
|---|---|
| Open, click, fill in, choose, press a key, wait, read | Work in a page of the app |
| Run a command | Runs one program directly, without a shell. It can repeat until something is true, such as a build being over |
| Check a value | Goes one way or another by a rule |
| Muse decides | Muse picks one of your options. Unsure, or signed out: you are asked |
| Muse writes | A summary, release notes, a reply |
| Ask me first | Nothing goes on until you say yes |
| Hand over to me | You do something in the page, such as signing in |
| Finish | Ends the run and says how it went |

Put a value into any field with `{{name}}`: an input, or what an earlier step kept. `{{info.title}}` takes one field of JSON.

## What needs your yes

- A command that changes something shows its exact line first. Your yes on an **Ask me first** step covers only the command lines shown in it, once.
- Text from a page, a command's output and Muse's words are only values. They cannot choose which program runs or add an option to it.
- `sudo` never runs. Commands other than `gh` and `curl` need a folder you allowed in Settings.
- A secret input can only be typed into a page. It is not saved, logged or sent to Muse.

## When a page changes

A step remembers more than an address: the words on the element, what it is and what is around it. If the address no longer fits, the app looks for the closest match, shows you the old and the new one and asks. After your yes the workflow is saved as a new version. If nothing fits, you can put the page right and try again, skip the step or stop.

## Runs and versions

Each run keeps what every step did and how it ended. Open one under **History**, play it back, or try again from the step that failed. Each save is a version you can go back to. Runs and workflows are files on this computer, under `workflows` in the app's data folder.

## The five that come with it

| Workflow | Needs | Changes something? |
|---|---|---|
| Check a pull request | `gh`, signed in | No |
| Merge and release | `gh`, signed in | Merges, then publishes. Asks before each |
| Deploy | `gh`, and a GitHub Actions workflow with `workflow_dispatch` | Starts it. Asks first |
| Check MST | Your mySecondTeacher sign-in | No |
| Check mail | Your mail's sign-in | No |

Check mail opens Gmail unless you change the address. Google may refuse to sign in inside an app; if it does, use the address of another mail service. For Check MST, give the address of the page that lists your assignments.
