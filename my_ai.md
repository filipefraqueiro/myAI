# My AI

# Rust

cargo build --release --features cli


Current model providers supported (Note that for some of the model you must have API keys to run them):

- ollama
- Openai
- groq
- gemini
- grok
- anthropic

Notes:

- Not all the model support tools, embendings and images
- The python function that are used as tools need to have a docstring and the input and output parameters well defined

Default CMDs:

- help
- activate voice
- rag

# Create a node

To create a node its required to add a new entry to the nodes dict defined in ai_nodes.py.

This node has the following structure:

NODE_NAME: dict
    Represents a single node in the workflow. Contains the following keys:

    model_provider : str
        The provider of the AI model. Example: "gemini".

    model : str
        The specific model variant to use. Example: "gemini-2.0-flash".

    prompts : list of str
        A list of system or initialization prompts to guide the model's behavior.
        Example: ["You are an assistant"].

    tools : dict
        A dictionary of tools that this node can use. Each tool includes:
            TOOL_NAME : dict
                runner : callable
                    The function to execute when this tool is invoked.
                constant_parameters : dict
                    A set of static parameters passed to the runner.
                    Example:
                        parameter_a : int
                        parameter_b : int

    output_format : Any or None
        Defines how the model's output should be formatted. None implies default handling.

    available_next_nodes : list of str
        Identifiers for nodes that can be executed after this one.

    are_next_nodes_conditional : bool
        If True, the transition to the next node(s) depends on some condition.
        If False, the next nodes are followed unconditionally.

    next_nodes_parallel : bool
        If True, next nodes are executed in parallel; otherwise, sequentially.

    store : bool
        If True, the node's output or internal state will be saved for future reference.

    use_store : bool
        If True, the node will read previously stored data instead of re-executing logic.
    
    conditions : dict, optional
        Specifies the logic to determine which next node to activate based on output.
        Example:
            "OTHER_NODE_NAME": {"if_output_contains": "something"}
        Supported condition types may include:
            - if_output_contains: str — checks if output includes a string
            - if_output_equals: Any — checks for exact match
            - if_key_exists: str — checks if a key is in the output (e.g., in a dict)

Example:

```code
"NODE_NAME": {
    "model_provider": "gemini",
    "model": "gemini-2.0-flash",
    "prompts": ["You are an assistant"],
    "tools": {
        "TOOL_NAME": {
            "runner": my_function,
            "constant_parameters": {
                "parameter_a": 1,
                "parameter_b": 2,
            },
        },
    },
    "output_format": None,
    "available_next_nodes": ["OTHER_NODE_NAME"],
    "are_next_nodes_conditional": False,
    "next_nodes_parallel": False,
    "store": True,
    "use_store": False,
    "conditions": {
        "OTHER_NODE_NAME": {
            "if_output_contains": "something",
        },
    },
},
```

# Python

Files:

- ai_base.py: this file has the running structure
- ai_utils.py: this contains some function that serve as support for the ai operations
- ai_model_providers.py: this file is where the model providers are defined
- ai_tools.py:: this file contains different tools (python functions) that the models can run
- ai_prompts.py: this file is where different prompts for the nodes can be defined
- ai_nodes.py: this file is where the nodes are defined
- ai_rag.py: this file takes care of the RAG process
- .env: this file is where you should save all the environment variables

## Run it

python3 manage.py ai_base.py

