# Authoring Guide

This document describes how to create scenes, entity templates, and sprite assets for Sightglass.

## 1. Scenes and Entity Templates

Scenes and entity templates are defined using hand-written [RON](https://github.com/ron-rs/ron) files. RON provides a human-readable format for describing entities and their components.

It is recommended to use descriptive filenames with a type suffix:

- `.Scene.ron` for scene definitions.
- `.EntityTemplate.ron` for reusable entity templates.

These suffixes are conventions rather than requirements.

### Scenes

A scene is a collection of entity templates. Each entry in a scene's entity list describes an entity to instantiate.

Scenes can reference reusable entity templates, define entities directly, or use entity arrays to create multiple instances of an entity with predictable transforms.

### Entity Templates

An entity template describes an entity through two collections:

- **Templates:** A list of filenames referencing other entity template files.
- **Components:** A list of components to attach to the entity.

Templates can inherit from multiple other templates. This allows common configurations to be shared between entities without duplicating their component definitions.

Template components are inserted before explicitly declared components. When multiple components of the same type are encountered, later components take precedence. Consequently, explicit components override inherited components.

This also applies when multiple templates contribute the same component type: the later component in the resolved ordering takes precedence.

### Entity Arrays

An entity array instantiates multiple copies of an entity template.

It has three properties:

- **Entity:** The entity template to instantiate.
- **Count:** The number of instances to create.
- **Offset:** The transform increment applied between consecutive instances.

The entity's initial transform is used as the base transform for the array. Each subsequent instance is offset relative to the previous one.

This makes entity arrays useful for creating repeated structures without manually defining every entity.

## 2. Components

Components describe an entity's properties and behavior.

### General Components

| Component | Description |
|---|---|
| `Label` | Assigns a string identifier to an entity. |
| `Sprite` | References an Aseprite sprite file by filename. |
| `InitialTransform` | Specifies the entity's initial position and rotation. |

### Physics Components

| Component | Description |
|---|---|
| `CollisionShape` | Defines the entity's collision geometry. |
| `RigidBodyType` | Determines whether the entity is fixed or dynamic. |
| `Friction` | Sets the surface friction coefficient. |
| `Bounciness` | Sets the restitution coefficient. |
| `Density` | Sets the density of the entity's collider. |
| `Damping` | Sets linear and angular damping. |

#### Rigid Body Types

Two rigid body types are supported:

- **Fixed:** The body is stationary and is not dynamically simulated.
- **Dynamic:** The body is affected by physics simulation.

#### Collision Shapes

The following collision shapes are supported:

- **Ball:** A circular collider defined by its radius.
- **Cuboid:** A rectangular collider defined by its half-width and half-height.
- **CapsuleX:** A horizontally oriented capsule defined by its half-height and radius.
- **CapsuleY:** A vertically oriented capsule defined by its half-height and radius.

For cuboids, half-width and half-height represent the distances from the center to the respective edges.

For capsules, half-height describes the half-length of the central segment, excluding the rounded ends.

### Interactions

Entities can define triggers that execute actions in response to events.

A trigger consists of an event and an associated action.

Currently, the following trigger is supported:

- **Clicked:** Activated when the entity is clicked.

The following actions are supported:

- **Inhabit:** Transfers control to another entity.
- **LoadScene:** Loads another scene using its filename.

#### Entity References

Actions that reference entities use an entity handle. Two forms are supported:

- **ThisEntity:** References the entity containing the action.
- **Label:** References an entity by its label.

Labels should be unique within a scene. Multiple entities sharing the same label are discouraged because selecting an entity through a label reference is undefined when multiple matches exist.

## 3. Sprite Authoring

Sprites are created using Aseprite and referenced by filename through the `Sprite` component.

Both `.ase` and `.aseprite` files are supported. The shorter `.ase` extension is preferred for brevity.

### Required Layers

Every sprite must contain exactly the following required layers:

| Layer | Purpose |
|---|---|
| `type` | Material type information. |
| `albd` | Albedo (surface color). |
| `norm` | Surface normal and optional signed distance field. |

Layer names are case-sensitive.

### Material Types

The red channel of the `type` layer identifies the material type of each pixel.

The supported material types are:

| Value | Material | Description |
|---|---|---|
| 0 | `NONE` | No material. |
| 1 | `REFLECTOR` | Reflective material. |
| 2 | `RESERVED` | Reserved for future use. |
| 3 | `REFRACTOR` | Refractive material. |
| 4 | `DIFFUSER` | Diffuse material. |

Material values are stored as integer channel values.

### Albedo

The RGB channels of the `albd` layer define the color of each pixel.

This layer contains the visible surface color information used by the rendering system.

### Normals

The red and green channels of the `norm` layer encode the surface normal of each pixel.

Normals are hand-authored and mapped into the range 0–1 (equivalently, 0–255 in 8-bit sprite storage).

The blue channel is reserved for an optional signed distance field (SDF).

#### Signed Distance Fields

An SDF provides additional distance information around sprite boundaries. This allows the renderer to produce smoother edges, particularly for objects that are not pixel-aligned.

SDFs are especially useful for objects that move or rotate freely, where ordinary pixel boundaries can become visually apparent.

Sprites containing SDFs must contain 2 pixels of padding around the bounding box of the object.

SDF generation can be automated using the following Aseprite script:

[Generate SDF — Aseprite Script](https://gist.github.com/ruccho/589615b38cc8abbb9648a8b4f7e56a7c)

After generating an SDF, merge it additively into the blue channel of the existing `norm` layer.

**Important:** SDF generation may expand the cel beyond the original canvas boundaries. This can cause the sprite to load incorrectly in Sightglass.

After generating an SDF, use **Sprite → Canvas Size → Trim content outside the canvas** in Aseprite to trim the expanded cel back to the canvas.

Do not skip this step.

## 4. Asset Loading Reference

For implementation details on how scenes, entity templates, and sprite assets are loaded, see [`src/assets.rs`](../src/assets.rs).

## 5. Before Loading Your Assets

The following points are useful to check when troubleshooting newly authored content.

### Scenes and Entity Templates

- Referenced template files should exist at the specified paths.
- Template inheritance order determines component precedence.
- Explicit components override inherited components of the same type.
- Entity labels should be unique when referenced by other entities.
- Entity array offsets are applied relative to the initial transform.
- Verify that entity transforms and physics properties produce the intended behavior.

### Sprites

- Sprite files should contain the `type`, `albd`, and `norm` layers.
- Layer names are case-sensitive.
- Material identifiers are stored in the red channel of `type`.
- Pixel colors are stored in the RGB channels of `albd`.
- Surface normals are encoded in the red and green channels of `norm`.
- Optional SDF data belongs in the blue channel of `norm`.
- After generating an SDF, use **Sprite → Canvas Size → Trim content outside the canvas** in Aseprite to ensure expanded cels remain within the canvas boundaries.

If an asset does not appear as expected, checking these properties is a good starting point.

---

*This document was drafted with assistance from OpenAI's ChatGPT. Technical specifications and project-specific details were provided by the project author, and the document was checked manually for correctness.*
